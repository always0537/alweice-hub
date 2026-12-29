//! Whether each installed plugin updates itself (PRD-67), in the `plugin_auto` table. One without a
//! row does. For the marketplaces that is in their own rows ([`super::marketplaces`]).
//!
//! Those that do are looked at after every round of checks ([`super::checks`]) and refresh, when
//! one is turned on, and once an hour. What there is to do becomes jobs as a user asks for
//! ([`super::service`]). The jobs of one look are a batch: the next look comes after the last of
//! them, with what the checks found meanwhile.

use std::collections::BTreeSet;
use std::sync::Arc;

use rusqlite::{Connection, params};

use super::checks;
use super::folder::same_name;
use super::installed::installed_from;
use super::list::in_store;
use super::marketplaces;
use super::package;
use super::pending::{self, Pending};
use super::removals;
use super::service::{Failure, Held, Inner, Plugins, Refused, Task};
use super::updates::{Newer, is_far, newer};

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
    #[cfg_attr(not(test), expect(dead_code, reason = "PRD67-S6 reads it"))]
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
    /// What the checks found since the last look.
    found: Found,
    /// Whether to look for plugins to update.
    is_asked: bool,
    /// Unix seconds of the last look; `None` when there was none since the start.
    looked_at: Option<i64>,
    batch: Option<Batch>,
    /// What was found before the last batch that is over.
    pub last: Option<Found>,
}

/// One look, and the jobs that came of it.
struct Batch {
    /// What the checks had found before it.
    found: Found,
    /// Whether the look goes on: there are no jobs yet.
    is_looking: bool,
    plugins: Vec<InBatch>,
}

/// A plugin that was looked at.
struct InBatch {
    /// The ids of its jobs that are not over.
    jobs: Vec<String>,
}

impl State {
    /// Whether nobody looks, and nothing that came of a look is left to do.
    #[cfg(test)]
    pub fn is_idle(&self) -> bool {
        self.batch.is_none() && !self.is_asked
    }
}

/// Has the plugins looked at that may be updated now, given what a round of checks `found`; once
/// the batch that goes on is over, if there is one. Only when [`super::service::Settings::auto`] is
/// on.
pub(super) fn look(inner: &Arc<Inner>, held: &mut Held, found: Found) {
    held.auto.found.add(found);
    held.auto.is_asked = true;
    start(inner, held);
}

/// Looks again when the last time is an hour ago: what failed is tried again then, whether or not a
/// marketplace is checked. Not while a round runs, whose end has them looked at.
pub(super) fn look_again(inner: &Arc<Inner>) {
    if !inner.settings.auto {
        return;
    }
    let now = inner.settings.clock.now();
    let mut held = inner.lock();
    let is_due = |at| checks::is_due(at, None, now);
    if held.auto.looked_at.is_none_or(is_due) && !held.checks.is_running() {
        look(inner, &mut held, Found::default());
    }
}

/// Starts the look that is asked for, unless a batch goes on.
fn start(inner: &Arc<Inner>, held: &mut Held) {
    let state = &mut held.auto;
    if held.stopping || !state.is_asked || state.batch.is_some() {
        return;
    }
    state.is_asked = false;
    state.looked_at = Some(inner.settings.clock.now());
    state.batch = Some(Batch {
        found: std::mem::take(&mut state.found),
        is_looking: true,
        plugins: Vec::new(),
    });
    while held.tasks.try_join_next().is_some() {}
    held.tasks.spawn(look_now(inner.clone()));
}

/// Gives the batch up when dropped, unless it is taken care of: after an error or a panic the next
/// one has what the checks found.
struct Working {
    inner: Arc<Inner>,
    is_done: bool,
}

impl Drop for Working {
    fn drop(&mut self) {
        if self.is_done {
            return;
        }
        let mut held = self.inner.lock();
        if let Some(batch) = held.auto.batch.take() {
            let later = std::mem::replace(&mut held.auto.found, batch.found);
            held.auto.found.add(later);
        }
        start(&self.inner, &mut held);
    }
}

async fn look_now(inner: Arc<Inner>) {
    let mut working = Working {
        inner: inner.clone(),
        is_done: false,
    };
    let shelf = inner.read_shelf().await;
    let reader = inner.clone();
    let read = tokio::task::spawn_blocking(move || {
        let _shelf = shelf;
        to_do(&reader)
    });
    let to_do = match read.await.map_err(|e| e.to_string()).flatten() {
        Ok(to_do) => to_do,
        Err(e) => {
            inner.internal(e);
            return;
        }
    };
    let has_jobs = to_do.iter().any(|tasks| !tasks.is_empty());
    ask_for(&inner, &mut inner.lock(), to_do);
    working.is_done = true;
    if has_jobs {
        inner.publish(false);
    }
}

/// What to do for each of the plugins that update themselves. Blocks, with the shelf held.
fn to_do(inner: &Inner) -> Result<Vec<Vec<Task>>, String> {
    let db = &inner.settings.db;
    let read = db.call_blocking(|c| Ok((all_off(c)?, removals::all(c)?, pending::all(c)?)));
    let (off, removals, mut left) = read?;
    left.retain(has_failed);
    let mut all = Vec::new();
    for own in package::installed(&inner.store()) {
        let name = &own.marker.plugin;
        let is_going = removals.iter().any(|r| same_name(&r.plugin, name));
        if is_going || !is_on(&off, name) {
            continue;
        }
        let marketplace = &own.marker.marketplace;
        let tasks = match newer(inner, &own)? {
            // This also does what is left to do in the agents.
            Newer::There(_, entry) => vec![Task::Update {
                marketplace: marketplace.clone(),
                plugin: name.clone(),
                is_far: is_far(&entry),
                is_auto: true,
            }],
            Newer::Nothing | Newer::Unchecked(..) | Newer::CantInstall => {
                let left = left.iter().filter(|row| same_name(&row.plugin, name));
                let again = left.map(|row| Task::Settle {
                    marketplace: marketplace.clone(),
                    plugin: name.clone(),
                    agent: row.agent.clone(),
                    is_auto: true,
                });
                again.collect()
            }
        };
        all.push(tasks);
    }
    Ok(all)
}

/// Whether what `row` says was tried, and is to be tried again unasked: not a move, at whose end the
/// user's own copy goes.
fn has_failed(row: &Pending) -> bool {
    row.own.is_none() && row.error.is_some()
}

/// Makes the jobs of the batch. A plugin a user has asked the same for is theirs, and not in it.
fn ask_for(inner: &Arc<Inner>, held: &mut Held, to_do: Vec<Vec<Task>>) {
    let mut plugins = Vec::new();
    for tasks in to_do {
        let mut jobs = Vec::new();
        let mut is_the_users = false;
        for task in tasks {
            match inner.put_in_line(held, task) {
                Ok((id, _)) if held.is_auto(&id) => jobs.push(id),
                Ok(_) => is_the_users = true,
                Err(Refused::Stopping) => return,
                // Its marketplace is being removed, and so nothing of it is installed any more.
                Err(_) => is_the_users = true,
            }
        }
        if !is_the_users {
            plugins.push(InBatch { jobs });
        }
    }
    if let Some(batch) = &mut held.auto.batch {
        batch.plugins = plugins;
        batch.is_looking = false;
    }
    end_batch(inner, held);
}

/// The job `id` is over, however it ended.
pub(super) fn job_ended(inner: &Arc<Inner>, held: &mut Held, id: &str) {
    if let Some(batch) = &mut held.auto.batch {
        for plugin in &mut batch.plugins {
            plugin.jobs.retain(|job| job != id);
        }
    }
    end_batch(inner, held);
}

/// The plugin of the job `id` is not in the batch any more: it is a user's job now, or was not to be
/// done when its turn came.
pub(super) fn leave_out(inner: &Arc<Inner>, held: &mut Held, id: &str) {
    if let Some(batch) = &mut held.auto.batch {
        let has_it = |plugin: &InBatch| plugin.jobs.iter().any(|job| job == id);
        batch.plugins.retain(|plugin| !has_it(plugin));
    }
    end_batch(inner, held);
}

/// Hands on what came of the batch when all its jobs are over, and looks again if that was asked for
/// meanwhile.
fn end_batch(inner: &Arc<Inner>, held: &mut Held) {
    let is_over = |batch: &mut Batch| {
        !batch.is_looking && batch.plugins.iter().all(|plugin| plugin.jobs.is_empty())
    };
    if let Some(batch) = held.auto.batch.take_if(is_over) {
        held.auto.last = Some(batch.found);
        start(inner, held);
    }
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
