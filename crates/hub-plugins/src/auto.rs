//! Whether each installed plugin updates itself (PRD-67), in the `plugin_auto` table. One without a
//! row does. For the marketplaces that is in their own rows ([`super::marketplaces`]).

use rusqlite::{Connection, params};

use super::folder::same_name;

/// The names of the plugins that do not update themselves.
pub(super) fn all_off(c: &Connection) -> rusqlite::Result<Vec<String>> {
    let mut rows = c.prepare("SELECT plugin FROM plugin_auto WHERE is_on = 0")?;
    rows.query_map([], |r| r.get(0))?.collect()
}

/// `off` is what [`all_off`] returned.
pub(super) fn is_on(off: &[String], plugin: &str) -> bool {
    !off.iter().any(|name| same_name(name, plugin))
}

/// Whether that changed anything.
pub(super) fn set(c: &Connection, plugin: &str, on: bool) -> rusqlite::Result<bool> {
    let changed = c.execute(
        "INSERT INTO plugin_auto (plugin, is_on)
         SELECT ?1, ?2
         WHERE ?2 = 0 OR EXISTS (SELECT 1 FROM plugin_auto WHERE plugin = ?1)
         ON CONFLICT (plugin) DO UPDATE SET is_on = excluded.is_on
         WHERE plugin_auto.is_on <> excluded.is_on",
        params![plugin, on],
    )?;
    Ok(changed > 0)
}

/// The plugin left the store, or another one takes its name there.
pub(super) fn forget(c: &Connection, plugin: &str) -> rusqlite::Result<()> {
    c.execute("DELETE FROM plugin_auto WHERE plugin = ?1", [plugin])?;
    Ok(())
}
