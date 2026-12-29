//! Whether each installed plugin updates itself (PRD-67), in the `plugin_auto` table. One without a
//! row does. For the marketplaces that is in their own rows ([`super::marketplaces`]).
//!
//! What the checks ([`super::checks`]) found is kept here for the updates.

use std::collections::BTreeSet;
use std::sync::Arc;

use rusqlite::{Connection, params};

use super::checks;
use super::folder::same_name;
use super::installed::installed_from;
use super::list::in_store;
use super::marketplaces;
use super::package;
use super::removals;
use super::service::{Failure, Held, Inner, Plugins, Refused, Task};

/// What one round of checks found.
#[derive(Default)]
#[cfg_attr(test, derive(Debug, PartialEq))]
pub(super) struct Found {
    /// The ids of the marketplaces that were checked, or refreshed.
    pub succeeded: BTreeSet<String>,
    pub failed: Vec<NotChecked>,
}

#[cfg_attr(test, derive(Debug, PartialEq))]
pub(super) struct NotChecked {
    /// Its id.
    pub marketplace: String,
    /// The name of one kept elsewhere; `None`: the marketplace itself.
    pub plugin: Option<String>,
    #[cfg_attr(not(test), expect(dead_code, reason = "PRD67-S2 reads it"))]
    pub why: Failure,
}

impl NotChecked {
    fn is_about(&self, other: &NotChecked) -> bool {
        self.marketplace == other.marketplace
            && match (&self.plugin, &other.plugin) {
                (Some(a), Some(b)) => same_name(a, b),
                (None, None) => true,
                _ => false,
            }
    }
}

impl Found {
    /// The marketplace was checked: what failed in it before is old, its plugins are looked at
    /// after it.
    pub fn succeed(&mut self, marketplace: &str) {
        self.forget_failures(marketplace);
        self.succeeded.insert(marketplace.to_string());
    }

    pub fn fail(&mut self, failed: NotChecked) {
        if failed.plugin.is_none() {
            self.succeeded.remove(&failed.marketplace);
        }
        self.failed.retain(|there| !there.is_about(&failed));
        self.failed.push(failed);
    }

    pub fn forget_failures(&mut self, marketplace: &str) {
        self.failed.retain(|there| there.marketplace != marketplace);
    }

    pub fn forget(&mut self, marketplace: &str) {
        self.forget_failures(marketplace);
        self.succeeded.remove(marketplace);
    }

    /// Adds what was found later, which counts where both say something.
    fn add(&mut self, later: Found) {
        for marketplace in later.succeeded {
            self.succeed(&marketplace);
        }
        for failed in later.failed {
            self.fail(failed);
        }
    }
}

#[derive(Default)]
pub(super) struct State {
    /// What nobody has looked at yet.
    pub found: Found,
    /// Whether to look for plugins to update.
    pub is_asked: bool,
}

/// Has the plugins looked at that may be updated now, given what a round of checks `found`. Only
/// when [`super::service::Settings::auto`] is on.
pub(super) fn look(_inner: &Arc<Inner>, held: &mut Held, found: Found) {
    held.auto.found.add(found);
    held.auto.is_asked = true;
}

/// Whether `task`, which the Hub asked for itself, is still to be done now that its turn has come:
/// the plugin can have been turned off since, or its user can have removed it.
pub(super) async fn is_wanted(inner: &Inner, task: &Task) -> Result<bool, Failure> {
    let (Some(marketplace), Some(plugin)) = (task.marketplace(), task.plugin()) else {
        return Ok(false);
    };
    if installed_from(inner, marketplace, plugin).await?.is_none() {
        return Ok(false);
    }
    let name = plugin.to_string();
    let read = inner
        .settings
        .db
        .call(move |c| Ok(is_on(&all_off(c)?, &name) && !removals::is_marked(c, &name)?));
    read.await.map_err(|e| inner.internal(e))
}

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

    /// Sets whether the installed plugin `name` updates itself, and has it looked at when it does
    /// from now on. Goes on to its end when the future is dropped.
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
            let changed = set.map_err(Refused::Internal)?.ok_or(Refused::Removing)?;
            if changed && on && inner.settings.auto {
                look(inner, &mut inner.lock(), Found::default());
            }
            Ok(changed)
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

#[cfg(test)]
mod tests;
