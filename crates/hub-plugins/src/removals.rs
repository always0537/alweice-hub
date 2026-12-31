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

pub(super) fn is_marked(c: &Connection, plugin: &str) -> rusqlite::Result<bool> {
    let sql = "SELECT EXISTS (SELECT 1 FROM plugin_removals WHERE plugin = ?1)";
    c.query_row(sql, [plugin], |r| r.get(0))
}

pub(super) fn forget(c: &Connection, plugin: &str) -> rusqlite::Result<()> {
    c.execute("DELETE FROM plugin_removals WHERE plugin = ?1", [plugin])?;
    Ok(())
}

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
            let _shelf = shelf;
            keep_marked(&inner, &marketplace, &plugin)
        });
        let kept = kept.await.map_err(|e| Refused::Internal(e.to_string()))?;
        if !kept.map_err(Refused::Internal)? {
            return Ok(None);
        }
        self.0.lock().forget_failures(&install);
        self.0.publish(true);
        self.enqueue(Task::Fill(Vec::new())).map(Some)
    }
}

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

pub(super) async fn refuse_marked(inner: &Inner, plugin: &str) -> Result<(), Refused> {
    let plugin = plugin.to_string();
    let read = inner.settings.db.call(move |c| is_marked(c, &plugin)).await;
    match read.map_err(Refused::Internal)? {
        true => Err(Refused::Removing),
        false => Ok(()),
    }
}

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
        let _ = plugins.enqueue(Task::Remove {
            marketplace: marker.marketplace,
            plugin: marker.plugin,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests;
