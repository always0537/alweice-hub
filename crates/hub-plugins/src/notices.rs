//! What the user is to be told of the plugins that update themselves (PRD-67), worked out after every
//! batch ([`super::auto`]): at most one notice of what was updated. The page does not say it
//! anywhere else.
//!
//! That something was told is written down before it is sent (ADR-67-3): a core that stops in between
//! tells it once less, and never again after every start.

use hub_agent_base::registry::Record;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::auto::{Found, Looked};
use super::folder::same_name;
use super::package::Installed;
use super::pending::{self, Pending};
use super::removals;
use super::service::{Held, Inner};
use super::settings::{self, Setting};

/// An update of a plugin that the user was not told of yet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Owed {
    /// The [`super::package::content_id`] of the new one. The store has another one when the core
    /// stopped before it was there.
    pub content: String,
    /// The ids of the agents where it turned the plugin off.
    pub off: Vec<String>,
}

/// One that makes no sense is as good as none.
pub(super) fn owed(c: &Connection, plugin: &str) -> rusqlite::Result<Option<Owed>> {
    let sql = "SELECT owed FROM plugin_auto WHERE plugin = ?1";
    let owed: Option<Option<String>> = c.query_row(sql, [plugin], |r| r.get(0)).optional()?;
    Ok(owed
        .flatten()
        .and_then(|owed| serde_json::from_str(&owed).ok()))
}

pub(super) fn owe(c: &Connection, plugin: &str, owed: Option<&Owed>) -> rusqlite::Result<()> {
    match owed {
        Some(owed) => c.execute(
            "INSERT INTO plugin_auto (plugin, owed) VALUES (?1, ?2)
             ON CONFLICT (plugin) DO UPDATE SET owed = excluded.owed",
            params![plugin, json!(owed).to_string()],
        )?,
        None => c.execute(
            "UPDATE plugin_auto SET owed = NULL WHERE plugin = ?1",
            [plugin],
        )?,
    };
    Ok(())
}

/// Nobody listens any more when the core stops.
pub(super) fn send(inner: &Inner, notice: Option<Value>) {
    if let Some(notice) = notice {
        let _ = inner.settings.notices.send(notice);
    }
}

fn notice(event: &str, of: &str, all: Vec<Value>) -> Option<Value> {
    let id = ulid::Ulid::new().to_string();
    (!all.is_empty()).then(|| json!({ "id": id, "event": event, of: all }))
}

/// The notice of every update that is owed and has reached an agent, which is not owed any more
/// then. Those that have not reached one wait. Not only of the plugins in the batch: a core can have
/// stopped before it told. Call it in a transaction, with the shelf held.
pub(super) fn updated(
    c: &Connection,
    installed: &[Installed],
    records: &[Record],
) -> rusqlite::Result<Option<Value>> {
    let (left, set, removals) = (pending::all(c)?, settings::all(c)?, removals::all(c)?);
    let mut updated = Vec::new();
    for own in installed {
        let name = &own.marker.plugin;
        if removals.iter().any(|r| same_name(&r.plugin, name)) {
            continue;
        }
        let Some(owed) = owed(c, name)? else {
            continue;
        };
        let is_there = own.marker.content.as_ref() == Some(&owed.content);
        if is_there && !has_reached_one(name, &left, &set) {
            continue;
        }
        owe(c, name, None)?;
        if is_there {
            let names = records.iter().filter(|r| owed.off.contains(&r.id));
            let off: Vec<&str> = names.map(|r| r.name.as_str()).collect();
            updated.push(json!({ "name": name, "version": own.version, "off": off }));
        }
    }
    Ok(notice("updated", "plugins", updated))
}

/// Whether an agent has what the store has of `plugin`, or none has to get it.
fn has_reached_one(plugin: &str, left: &[Pending], set: &[Setting]) -> bool {
    let left = left.iter().filter(|row| same_name(&row.plugin, plugin));
    let behind: Vec<&str> = left.map(|row| row.agent.as_str()).collect();
    let mut set = set.iter().filter(|set| same_name(&set.plugin, plugin));
    behind.is_empty() || set.any(|set| !behind.contains(&set.agent.as_str()))
}

/// A batch is over: what the checks had `found` before it, and what became of its plugins.
pub(super) fn hand_over(held: &mut Held, found: Found, looked: Vec<Looked>) {
    held.auto.last = Some((found, looked));
}

#[cfg(test)]
mod tests;
