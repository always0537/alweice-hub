//! Whether each installed plugin is on in each agent, in the `plugin_settings` table (ADR-64-1).
//! The agents are changed to this, never the other way round, but for what nobody knows yet: that
//! is written down as the agent has it ([`keep`]).

use std::sync::Arc;

use rusqlite::{Connection, OptionalExtension, Row, params};

use super::agents::Asked;
use super::folder::same_name;
use super::list::in_store;
use super::package::{self, Installed};
use super::pending::Pending;
use super::removals;
use super::service::Inner;

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Setting {
    /// The agent's id.
    pub agent: String,
    pub plugin: String,
    pub is_on: bool,
}

const SELECT: &str = "SELECT agent_id, plugin, is_on FROM plugin_settings";

fn read(r: &Row) -> rusqlite::Result<Setting> {
    Ok(Setting {
        agent: r.get(0)?,
        plugin: r.get(1)?,
        is_on: r.get(2)?,
    })
}

pub(super) fn all(c: &Connection) -> rusqlite::Result<Vec<Setting>> {
    let mut rows = c.prepare(SELECT)?;
    rows.query_map([], read)?.collect()
}

/// `None` when nobody knows.
pub(super) fn find(c: &Connection, agent: &str, plugin: &str) -> rusqlite::Result<Option<bool>> {
    let sql = format!("{SELECT} WHERE agent_id = ?1 AND plugin = ?2");
    let row = c.query_row(&sql, [agent, plugin], read).optional()?;
    Ok(row.map(|row| row.is_on))
}

/// [`find`] among `rows`.
pub(super) fn is_on(rows: &[Setting], agent: &str, plugin: &str) -> Option<bool> {
    let mut rows = rows.iter();
    let row = rows.find(|row| row.agent == agent && same_name(&row.plugin, plugin));
    row.map(|row| row.is_on)
}

/// Writes none for an agent that was removed meanwhile.
pub(super) fn set(c: &Connection, agent: &str, plugin: &str, on: bool) -> rusqlite::Result<()> {
    c.execute(
        "INSERT INTO plugin_settings (agent_id, plugin, is_on)
         SELECT ?1, ?2, ?3 WHERE EXISTS (SELECT 1 FROM agents WHERE id = ?1)
         ON CONFLICT (agent_id, plugin) DO UPDATE SET is_on = excluded.is_on",
        params![agent, plugin, on],
    )?;
    Ok(())
}

/// [`set`] where nothing is written, nor anything that is still to be done; whether it was.
fn add(c: &Connection, new: &Setting) -> rusqlite::Result<bool> {
    let added = c.execute(
        "INSERT INTO plugin_settings (agent_id, plugin, is_on)
         SELECT ?1, ?2, ?3
         WHERE EXISTS (SELECT 1 FROM agents WHERE id = ?1)
           AND NOT EXISTS (SELECT 1 FROM plugin_pending WHERE agent_id = ?1 AND plugin = ?2)
         ON CONFLICT DO NOTHING",
        params![new.agent, new.plugin, new.is_on],
    )?;
    Ok(added > 0)
}

/// In every agent.
pub(super) fn forget(c: &Connection, plugin: &str) -> rusqlite::Result<()> {
    c.execute("DELETE FROM plugin_settings WHERE plugin = ?1", [plugin])?;
    Ok(())
}

/// How `agent` has the plugin `there`; `None` when that says nothing of what its user wants.
fn as_it_is(agent: &Asked, there: &Installed) -> Option<bool> {
    let driver = agent.driver.as_ref()?;
    if agent.view.error.is_some() {
        return None;
    }
    let name = &there.marker.plugin;
    match agent.plugin(name, true) {
        Some(own) => Some(own.enabled),
        // Off is not installed there.
        None if driver.get().one_per_name() && agent.plugin(name, false).is_none() => Some(false),
        None => None,
    }
}

/// Writes down how the agents `asked` have the plugins `installed`, where nobody knows it yet.
/// `left` is what was still to be done before they were asked: what they said of such a plugin can
/// be halfway.
pub(super) async fn keep(
    inner: &Arc<Inner>,
    asked: &[Asked],
    installed: &[Installed],
    left: &[Pending],
) -> Result<(), String> {
    let known = inner.settings.db.call(|c| all(c)).await?;
    let mut new = Vec::new();
    for agent in asked {
        for there in installed {
            let (id, plugin) = (&agent.view.id, &there.marker.plugin);
            let is_left = |row: &Pending| row.agent == *id && same_name(&row.plugin, plugin);
            if is_on(&known, id, plugin).is_some() || left.iter().any(is_left) {
                continue;
            }
            if let Some(is_on) = as_it_is(agent, there) {
                let setting = Setting {
                    agent: id.clone(),
                    plugin: plugin.clone(),
                    is_on,
                };
                new.push((setting, there.marker.clone()));
            }
        }
    }
    if new.is_empty() {
        return Ok(());
    }

    // Until it is written: a plugin leaves the store, and its rows go, with the shelf held for
    // writing.
    let shelf = inner.read_shelf().await;
    let writer = inner.clone();
    let written = tokio::task::spawn_blocking(move || {
        let _shelf = shelf;
        let installed = package::installed(&writer.store());
        // Another one of its name says nothing of this one.
        new.retain(|(setting, marker)| {
            in_store(&installed, &setting.plugin).is_some_and(|there| there.marker == *marker)
        });
        writer.settings.db.call_blocking(|c| {
            let tx = c.transaction()?;
            let mut is_any = false;
            for (setting, _) in &new {
                if !removals::is_marked(&tx, &setting.plugin)? {
                    is_any |= add(&tx, setting)?;
                }
            }
            tx.commit()?;
            Ok(is_any)
        })
    });
    if written.await.map_err(|e| e.to_string())?? {
        inner.publish(true);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
