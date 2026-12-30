use std::path::Path;

use rusqlite::{Connection, params};

use super::db::internal;
use super::{SessionError, Sessions};

const RECENT_FOLDERS_KEPT: i64 = 30;

pub(super) fn record(conn: &Connection, agent_id: &str, path: &str) -> Result<(), SessionError> {
    let key = hub_platform::dir_key(Path::new(path));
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

impl Sessions {
    pub async fn recent_folders(&self, agent_id: &str) -> Result<Vec<RecentFolder>, SessionError> {
        let agent_id = agent_id.to_string();
        self.with_db(move |conn| {
            let exists: bool = conn
                .query_row(
                    "SELECT EXISTS (SELECT 1 FROM agents WHERE id = ?1)",
                    [&agent_id],
                    |r| r.get(0),
                )
                .map_err(internal)?;
            if !exists {
                return Err(SessionError::AgentNotFound);
            }
            entries(conn, &agent_id)
        })
        .await
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentFolder {
    pub path: String,
    pub used: i64,
}

fn entries(conn: &Connection, agent_id: &str) -> Result<Vec<RecentFolder>, SessionError> {
    let mut stmt = conn
        .prepare(
            "SELECT path, used FROM recent_folders WHERE agent_id = ?1 ORDER BY used DESC LIMIT ?2",
        )
        .map_err(internal)?;
    stmt.query_map(params![agent_id, RECENT_FOLDERS_KEPT], |r| {
        Ok(RecentFolder {
            path: r.get(0)?,
            used: r.get(1)?,
        })
    })
    .map_err(internal)?
    .collect::<rusqlite::Result<Vec<_>>>()
    .map_err(internal)
}

#[cfg(test)]
pub(super) fn list(conn: &Connection, agent_id: &str) -> Result<Vec<String>, SessionError> {
    Ok(entries(conn, agent_id)?
        .into_iter()
        .map(|f| f.path)
        .collect())
}

#[cfg(test)]
mod tests;
