//! The folders made the root of the file panel (PRD-43), the 10 most recent of this machine, so
//! every browser gets the same list.

use std::path::Path;

use rusqlite::{Connection, params};

/// How many folders are kept.
const KEPT: i64 = 10;

/// Puts `path`, already normalized, first in the list and drops whatever falls past the last
/// kept place.
#[allow(dead_code)]
fn record(conn: &mut Connection, path: &Path) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    tx.execute(
        "INSERT INTO file_roots (folder_key, path, used)
         VALUES (?1, ?2, (SELECT COALESCE(MAX(used), 0) + 1 FROM file_roots))
         ON CONFLICT (folder_key) DO UPDATE SET path = excluded.path, used = excluded.used",
        params![hub_platform::dir_key(path), path.to_string_lossy()],
    )?;
    tx.execute(
        "DELETE FROM file_roots WHERE folder_key NOT IN (
             SELECT folder_key FROM file_roots ORDER BY used DESC LIMIT ?1
         )",
        [KEPT],
    )?;
    tx.commit()
}

/// The folders' paths, the most recent first.
#[allow(dead_code)]
fn entries(conn: &Connection) -> rusqlite::Result<Vec<String>> {
    conn.prepare("SELECT path FROM file_roots ORDER BY used DESC")?
        .query_map([], |r| r.get(0))?
        .collect()
}

#[cfg(test)]
mod tests;
