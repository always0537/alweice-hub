//! The plugins turned on and off for one project in one agent (PRD-54), kept in the
//! `project_plugins` table. Neither the project's files nor the agent's own settings hold them:
//! an agent is given them when it starts (ADR-54-1).

use std::collections::BTreeMap;

use rusqlite::{Connection, params};

/// What is set in the agent with the id `agent`: each project's plugins by the project's key,
/// and whether each is on.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "used once agents start with their project's plugins"
    )
)]
pub(super) fn of_agent(
    conn: &Connection,
    agent: &str,
) -> rusqlite::Result<BTreeMap<String, BTreeMap<String, bool>>> {
    let mut rows =
        conn.prepare("SELECT project_key, plugin, is_on FROM project_plugins WHERE agent_id = ?1")?;
    let mut found: BTreeMap<String, BTreeMap<String, bool>> = BTreeMap::new();
    for row in rows.query_map([agent], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))? {
        let (project, plugin, on) = row?;
        found.entry(project).or_default().insert(plugin, on);
    }
    Ok(found)
}

/// Turns `plugin` on or off for a project; `None` forgets what was set.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "used once a project's plugins can be changed")
)]
pub(super) fn set(
    conn: &Connection,
    agent: &str,
    project: &str,
    plugin: &str,
    on: Option<bool>,
) -> rusqlite::Result<()> {
    match on {
        Some(on) => conn.execute(
            "INSERT INTO project_plugins (agent_id, project_key, plugin, is_on)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT DO UPDATE SET plugin = excluded.plugin, is_on = excluded.is_on",
            params![agent, project, plugin, on],
        ),
        None => conn.execute(
            "DELETE FROM project_plugins
             WHERE agent_id = ?1 AND project_key = ?2 AND plugin = ?3",
            [agent, project, plugin],
        ),
    }?;
    Ok(())
}

/// Removes what every project has set for `plugin`.
pub(super) fn forget(conn: &Connection, plugin: &str) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM project_plugins WHERE plugin = ?1", [plugin])?;
    Ok(())
}

#[cfg(test)]
mod tests;
