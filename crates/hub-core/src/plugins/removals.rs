//! The plugins the user removed that are not gone from every agent and the store yet, in the
//! `plugin_removals` table. One that is marked here is as good as not installed to all but the job
//! that removes it.

use rusqlite::Connection;

use super::pending;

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

/// Ask this in the transaction that writes what depends on it: a request marks at any moment.
pub(super) fn is_marked(c: &Connection, plugin: &str) -> rusqlite::Result<bool> {
    let sql = "SELECT EXISTS (SELECT 1 FROM plugin_removals WHERE plugin = ?1)";
    c.query_row(sql, [plugin], |r| r.get(0))
}

pub(super) fn forget(c: &Connection, plugin: &str) -> rusqlite::Result<()> {
    c.execute("DELETE FROM plugin_removals WHERE plugin = ?1", [plugin])?;
    Ok(())
}
