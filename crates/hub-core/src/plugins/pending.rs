//! What a plugin is still to become in an agent, in the `plugin_pending` table (ADR-55-4). A row
//! is written before the agent is changed and deleted once the agent is so.

use rusqlite::{Connection, OptionalExtension, Row, params};

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Pending {
    /// The agent's id.
    pub agent: String,
    pub plugin: String,
    pub is_on: bool,
    /// The marketplace of the user's own copy that is to go, which is empty for an agent that
    /// goes by name alone; `None` when the Hub's copy is updated or installed.
    pub own: Option<String>,
    /// Whether the agent had the Hub's copy when this was written.
    pub had_ours: bool,
    /// Why it failed the last time.
    pub error: Option<String>,
}

const SELECT: &str = "SELECT agent_id, plugin, is_on, own, had_ours, error FROM plugin_pending";

fn read(r: &Row) -> rusqlite::Result<Pending> {
    Ok(Pending {
        agent: r.get(0)?,
        plugin: r.get(1)?,
        is_on: r.get(2)?,
        own: r.get(3)?,
        had_ours: r.get(4)?,
        error: r.get(5)?,
    })
}

/// Every one, in the order they were written.
pub(super) fn all(c: &Connection) -> rusqlite::Result<Vec<Pending>> {
    let mut rows = c.prepare(&format!("{SELECT} ORDER BY rowid"))?;
    rows.query_map([], read)?.collect()
}

pub(super) fn find(c: &Connection, agent: &str, plugin: &str) -> rusqlite::Result<Option<Pending>> {
    let sql = format!("{SELECT} WHERE agent_id = ?1 AND plugin = ?2");
    c.query_row(&sql, [agent, plugin], read).optional()
}

/// Those of `plugin`, in every agent.
pub(super) fn of_plugin(c: &Connection, plugin: &str) -> rusqlite::Result<Vec<Pending>> {
    let mut rows = c.prepare(&format!("{SELECT} WHERE plugin = ?1 ORDER BY rowid"))?;
    rows.query_map([plugin], read)?.collect()
}

/// Leaves one that is there for the agent and the plugin as it is, and writes none for an agent
/// that was removed meanwhile.
pub(super) fn add(c: &Connection, new: &Pending) -> rusqlite::Result<()> {
    c.execute(
        "INSERT INTO plugin_pending (agent_id, plugin, is_on, own, had_ours, error)
         SELECT ?1, ?2, ?3, ?4, ?5, ?6 WHERE EXISTS (SELECT 1 FROM agents WHERE id = ?1)
         ON CONFLICT DO NOTHING",
        params![
            new.agent,
            new.plugin,
            new.is_on,
            new.own,
            new.had_ours,
            new.error
        ],
    )?;
    Ok(())
}

/// [`add`] for the user's own copy that is to go. An update that was not finished becomes this.
/// Whether it was to be on is about the Hub's copy, so it only counts while the agent has that.
/// One that is there for the same move stays as it is.
pub(super) fn add_move(c: &Connection, new: &Pending) -> rusqlite::Result<()> {
    add(c, new)?;
    c.execute(
        "UPDATE plugin_pending SET own = ?3, had_ours = ?4, error = NULL,
             is_on = CASE WHEN ?4 THEN is_on ELSE ?5 END
         WHERE agent_id = ?1 AND plugin = ?2 AND own IS NOT ?3",
        params![new.agent, new.plugin, new.own, new.had_ours, new.is_on],
    )?;
    Ok(())
}

/// [`add`] for a plugin that is new in the store: what is left there of an earlier one of its name
/// does not count, but for a move, whose backup can be the only copy the user has.
pub(super) fn add_new(c: &Connection, new: &Pending) -> rusqlite::Result<()> {
    forget_new(c, &new.agent, &new.plugin)?;
    add(c, new)
}

/// Takes back [`add_new`].
pub(super) fn forget_new(c: &Connection, agent: &str, plugin: &str) -> rusqlite::Result<()> {
    c.execute(
        "DELETE FROM plugin_pending WHERE agent_id = ?1 AND plugin = ?2 AND own IS NULL",
        [agent, plugin],
    )?;
    Ok(())
}

/// Whether there is one.
pub(super) fn set_on(
    c: &Connection,
    agent: &str,
    plugin: &str,
    on: bool,
) -> rusqlite::Result<bool> {
    let changed = c.execute(
        "UPDATE plugin_pending SET is_on = ?3 WHERE agent_id = ?1 AND plugin = ?2",
        params![agent, plugin, on],
    )?;
    Ok(changed > 0)
}

/// The plugin is to be off when it is installed, where one is still to be. A row for a copy the
/// agent had does nothing once that is gone.
pub(super) fn turn_off_new(c: &Connection, agent: &str, plugin: &str) -> rusqlite::Result<()> {
    c.execute(
        "UPDATE plugin_pending SET is_on = 0
         WHERE agent_id = ?1 AND plugin = ?2 AND own IS NULL AND NOT had_ours",
        [agent, plugin],
    )?;
    Ok(())
}

pub(super) fn set_error(
    c: &Connection,
    agent: &str,
    plugin: &str,
    error: &str,
) -> rusqlite::Result<()> {
    c.execute(
        "UPDATE plugin_pending SET error = ?3 WHERE agent_id = ?1 AND plugin = ?2",
        [agent, plugin, error],
    )?;
    Ok(())
}

/// The agent is as it was to become.
pub(super) fn done(c: &Connection, agent: &str, plugin: &str) -> rusqlite::Result<()> {
    c.execute(
        "DELETE FROM plugin_pending WHERE agent_id = ?1 AND plugin = ?2",
        [agent, plugin],
    )?;
    Ok(())
}

/// In every agent.
pub(super) fn forget(c: &Connection, plugin: &str) -> rusqlite::Result<()> {
    c.execute("DELETE FROM plugin_pending WHERE plugin = ?1", [plugin])?;
    Ok(())
}

/// Leaves the rows of `plugin` as they were when `before` was read.
pub(super) fn restore(
    c: &mut Connection,
    plugin: &str,
    before: &[Pending],
) -> rusqlite::Result<()> {
    let tx = c.transaction()?;
    forget(&tx, plugin)?;
    for row in before {
        add(&tx, row)?;
    }
    tx.commit()
}

#[cfg(test)]
mod tests;
