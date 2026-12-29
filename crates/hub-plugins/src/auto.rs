//! Whether each installed plugin updates itself (PRD-67), in the `plugin_auto` table. One without a
//! row does. For the marketplaces that is in their own rows ([`super::marketplaces`]).

use std::sync::Arc;

use rusqlite::{Connection, params};

use super::checks;
use super::folder::same_name;
use super::list::in_store;
use super::marketplaces;
use super::package;
use super::removals;
use super::service::{Inner, Plugins, Refused};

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

impl Plugins {
    /// Sets whether the marketplace `id` updates itself, and starts to check it when it does from
    /// now on and is due. Goes on to its end when the future is dropped.
    pub(crate) async fn set_marketplace_auto(&self, id: String, on: bool) -> Result<(), Refused> {
        self.set_auto(move |inner| {
            let set = inner.settings.db.call_blocking(|c| {
                let tx = c.transaction()?;
                if marketplaces::url(&tx, &id)?.is_none() {
                    return Ok(None);
                }
                let changed = marketplaces::set_auto_update(&tx, &id, on)?;
                tx.commit()?;
                Ok(Some(changed))
            });
            let changed = set.map_err(Refused::Internal)?.ok_or(Refused::NotFound)?;
            // It is set all the same; the next minute looks again.
            if changed
                && on
                && let Err(e) = checks::start_due(inner)
            {
                inner.internal(e);
            }
            Ok(changed)
        })
        .await
    }

    /// Sets whether the installed plugin `name` updates itself. Goes on to its end when the future
    /// is dropped.
    pub(crate) async fn set_plugin_auto(&self, name: String, on: bool) -> Result<(), Refused> {
        self.set_auto(move |inner| {
            let installed = package::installed(&inner.store());
            let there = in_store(&installed, &name).ok_or(Refused::NotFound)?;
            let name = &there.marker.plugin;
            let set = inner.settings.db.call_blocking(|c| {
                let tx = c.transaction()?;
                if removals::is_marked(&tx, name)? {
                    return Ok(None);
                }
                let changed = set(&tx, name, on)?;
                tx.commit()?;
                Ok(Some(changed))
            });
            set.map_err(Refused::Internal)?.ok_or(Refused::Removing)
        })
        .await
    }

    /// Runs `set`, which says whether it changed anything, and tells the pages when it did. The
    /// shelf is held the whole time: a plugin that has just left the store would get a row that
    /// nobody deletes, and a marketplace that was removed would stay in the round.
    async fn set_auto(
        &self,
        set: impl FnOnce(&Arc<Inner>) -> Result<bool, Refused> + Send + 'static,
    ) -> Result<(), Refused> {
        let shelf = self.0.read_shelf().await;
        let inner = self.0.clone();
        let done = tokio::task::spawn_blocking(move || {
            let _shelf = shelf;
            if set(&inner)? {
                inner.publish(true);
            }
            Ok(())
        });
        done.await.map_err(|e| Refused::Internal(e.to_string()))?
    }
}
