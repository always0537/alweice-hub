//! The plugins the user removed that are not gone from every agent and the store yet, in the
//! `plugin_removals` table. One that is marked here is as good as not installed to all but the job
//! that removes it.
//!
//! A mark outlives the core: the next start goes on with it, once. After a failure nobody else
//! tries again unasked. Installing the plugin again takes the mark back.

use hub_agent_base::quota::mask;
use hub_agent_base::registry;
use rusqlite::{Connection, params};

use super::list::in_store;
use super::package;
use super::pending;
use super::service::{Failure, Inner, Plugins, Refused, Task};
use super::settings;

pub(super) struct Removal {
    pub plugin: String,
    /// Why it failed the last time; `None` when it was not tried yet, or the try was cut off.
    pub error: Option<String>,
}

pub(super) fn all(c: &Connection) -> rusqlite::Result<Vec<Removal>> {
    let mut rows = c.prepare("SELECT plugin, error FROM plugin_removals ORDER BY rowid")?;
    let read = |r: &rusqlite::Row| {
        Ok(Removal {
            plugin: r.get(0)?,
            error: r.get(1)?,
        })
    };
    rows.query_map([], read)?.collect()
}

/// Marks `plugin`, and forgets why it could not be removed before. What the agents were still to
/// become goes too, but for a move, whose backup can be the only copy the user has.
pub(super) fn mark(c: &mut Connection, plugin: &str) -> rusqlite::Result<()> {
    let tx = c.transaction()?;
    tx.execute(
        "INSERT INTO plugin_removals (plugin) VALUES (?1)
         ON CONFLICT (plugin) DO UPDATE SET error = NULL",
        [plugin],
    )?;
    pending::forget_but_moves(&tx, plugin)?;
    tx.commit()
}

/// A request marks at any moment: what is written for the agents to become is written in the
/// transaction that asks this.
pub(super) fn is_marked(c: &Connection, plugin: &str) -> rusqlite::Result<bool> {
    let sql = "SELECT EXISTS (SELECT 1 FROM plugin_removals WHERE plugin = ?1)";
    c.query_row(sql, [plugin], |r| r.get(0))
}

pub(super) fn forget(c: &Connection, plugin: &str) -> rusqlite::Result<()> {
    c.execute("DELETE FROM plugin_removals WHERE plugin = ?1", [plugin])?;
    Ok(())
}

/// Keeps why the job that removes `plugin` failed: each agent has its own reason.
pub(super) async fn keep_error(inner: &Inner, plugin: &str, why: &Failure) {
    let in_agents = why.failures.iter();
    let in_agents = in_agents.map(|failed| format!("{}: {}", mask(&failed.name), failed.message));
    let error = match why.failures.is_empty() {
        true => why.message.clone(),
        false => in_agents.collect::<Vec<_>>().join("; "),
    };
    let plugin = plugin.to_string();
    let kept = inner.settings.db.call(move |c| {
        let sql = "UPDATE plugin_removals SET error = ?2 WHERE plugin = ?1";
        c.execute(sql, params![plugin, error])
    });
    if let Err(e) = kept.await {
        inner.internal(e);
    }
}

impl Plugins {
    /// Keeps `plugin` of the marketplace with the id `marketplace`, which was to be removed: it is
    /// to be on in every agent that can use it, as after an install, and the store has it still.
    /// The id of the job that brings the agents to that; `None` when the plugin is not marked, or a
    /// job is about to remove it.
    pub(super) async fn keep(
        &self,
        marketplace: &str,
        plugin: &str,
    ) -> Result<Option<String>, Refused> {
        let shelf = self.0.read_shelf().await;
        let inner = self.0.clone();
        let install = Task::Install {
            marketplace: marketplace.to_string(),
            plugin: plugin.to_string(),
            is_far: false,
        };
        let (marketplace, plugin) = (marketplace.to_string(), plugin.to_string());
        let kept = tokio::task::spawn_blocking(move || {
            // Until it is written: the plugin cannot leave the store meanwhile.
            let _shelf = shelf;
            keep_marked(&inner, &marketplace, &plugin)
        });
        let kept = kept.await.map_err(|e| Refused::Internal(e.to_string()))?;
        if !kept.map_err(Refused::Internal)? {
            return Ok(None);
        }
        // As any install does: why it could not be removed is old now.
        self.0.lock().forget_failures(&install);
        self.0.publish(true);
        self.enqueue(Task::Fill(Vec::new())).map(Some)
    }
}

/// Whether it was marked, and is not any more. Blocks, with the shelf held.
fn keep_marked(inner: &Inner, marketplace: &str, plugin: &str) -> Result<bool, String> {
    let installed = package::installed(&inner.store());
    let there = in_store(&installed, plugin);
    let Some(there) = there.filter(|there| there.marker.marketplace == marketplace) else {
        return Ok(false);
    };
    let name = &there.marker.plugin;
    let tasks = inner.lock().unfinished_tasks();
    if tasks.iter().any(|task| task.removes(name)) {
        return Ok(false);
    }
    let db = &inner.settings.db;
    let records = db.call_blocking(|c| Ok(registry::records(c)))?;
    let records = records.map_err(|e| e.to_string())?;
    // Whether or not its CLI is there now.
    let users = records.iter().filter(|record| {
        let kind = inner.settings.kinds.find(&record.kind);
        kind.is_some_and(|kind| inner.driver(kind).get().usable(&there.mcp))
    });
    let users: Vec<&str> = users.map(|record| record.id.as_str()).collect();
    db.call_blocking(|c| {
        let tx = c.transaction()?;
        if !is_marked(&tx, name)? {
            return Ok(false);
        }
        forget(&tx, name)?;
        for agent in users {
            settings::set(&tx, agent, name, true)?;
        }
        tx.commit()?;
        Ok(true)
    })
}

/// Before `plugin` is changed by a request, or by a job that does not remove it.
pub(super) async fn refuse_marked(inner: &Inner, plugin: &str) -> Result<(), Refused> {
    let plugin = plugin.to_string();
    let read = inner.settings.db.call(move |c| is_marked(c, &plugin)).await;
    match read.map_err(Refused::Internal)? {
        true => Err(Refused::Removing),
        false => Ok(()),
    }
}

/// Goes on with what a core that stopped, or failed, left: a job for each plugin that is still in
/// the store. Only once the store is put right.
pub(super) async fn go_on(plugins: &Plugins) -> Result<(), String> {
    let inner = plugins.0.clone();
    let left = tokio::task::spawn_blocking(move || {
        let marks = inner.settings.db.call_blocking(|c| all(c))?;
        let installed = package::installed(&inner.store());
        let mut left = Vec::new();
        for Removal { plugin, .. } in marks {
            if let Some(there) = in_store(&installed, &plugin) {
                left.push(there.marker.clone());
            } else if package::is_gone(&inner.store(), &plugin)? {
                inner.settings.db.call_blocking(|c| forget(c, &plugin))?;
            }
        }
        Ok::<_, String>(left)
    });
    for marker in left.await.map_err(|e| e.to_string())?? {
        // Refused only when the core stops.
        let _ = plugins.enqueue(Task::Remove {
            marketplace: marker.marketplace,
            plugin: marker.plugin,
        });
    }
    Ok(())
}
