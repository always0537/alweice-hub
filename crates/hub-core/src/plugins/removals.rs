//! The plugins the user removed that are not gone from every agent and the store yet, in the
//! `plugin_removals` table. One that is marked here is as good as not installed to all but the job
//! that removes it.
//!
//! A mark outlives the core: the next start goes on with it, once. After a failure nobody else
//! tries again unasked.

use hub_agent::quota::mask;
use rusqlite::{Connection, params};

use super::list::in_store;
use super::package;
use super::pending;
use super::service::{Failure, Inner, Plugins, Refused, Task};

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
