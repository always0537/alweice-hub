//! The folders each agent last opened a session in (PRD-36). Recorded only by `db::insert`, in the
//! transaction that adds the session, so a session that could not be added leaves no trace.

use std::path::Path;

use rusqlite::{Connection, params};

use super::SessionError;
use super::db::internal;

/// How many folders are kept per agent.
const RECENT_FOLDERS_KEPT: i64 = 30;

/// Puts `path` first in the agent's list and drops whatever falls past the last kept place.
pub(super) fn record(conn: &Connection, agent_id: &str, path: &str) -> Result<(), SessionError> {
    let key = hub_platform::dir_key(Path::new(path));
    // The highest of the whole table, not of this agent: one counter orders every write.
    let used: i64 = conn
        .query_row(
            "SELECT COALESCE(MAX(used), 0) + 1 FROM recent_folders",
            [],
            |r| r.get(0),
        )
        .map_err(internal)?;
    conn.execute(
        "INSERT INTO recent_folders (agent_id, folder_key, path, used) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (agent_id, folder_key) DO UPDATE SET path = excluded.path, used = excluded.used",
        params![agent_id, key, path, used],
    )
    .map_err(internal)?;
    conn.execute(
        "DELETE FROM recent_folders WHERE agent_id = ?1 AND folder_key NOT IN (
             SELECT folder_key FROM recent_folders WHERE agent_id = ?1 ORDER BY used DESC LIMIT ?2
         )",
        params![agent_id, RECENT_FOLDERS_KEPT],
    )
    .map_err(internal)?;
    Ok(())
}

/// The agent's folders, the most recent first.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "used by the recent-folders route")
)]
pub(super) fn list(conn: &Connection, agent_id: &str) -> Result<Vec<String>, SessionError> {
    let mut stmt = conn
        .prepare("SELECT path FROM recent_folders WHERE agent_id = ?1 ORDER BY used DESC LIMIT ?2")
        .map_err(internal)?;
    stmt.query_map(params![agent_id, RECENT_FOLDERS_KEPT], |r| r.get(0))
        .map_err(internal)?
        .collect::<rusqlite::Result<Vec<String>>>()
        .map_err(internal)
}

#[cfg(test)]
mod tests;
