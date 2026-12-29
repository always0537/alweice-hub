//! Whether each installed plugin updates itself (PRD-67), in the `plugin_auto` table. One without a
//! row does. For the marketplaces that is in their own rows ([`super::marketplaces`]).
//!
//! Those that do are looked at after every round of checks ([`super::checks`]) and refresh, when
//! one is turned on, and once an hour. What there is to do becomes jobs as a user asks for
//! ([`super::service`]). The jobs of one look are a batch: the next look comes after the last of
//! them, with what the checks found meanwhile.

use std::collections::BTreeSet;
use std::sync::Arc;

use hub_agent_base::plugins::Marker;
use hub_agent_base::registry::{self, Record};
use hub_base::auth::sha256_hex;
use rusqlite::{Connection, params};
use serde_json::{Value, json};

use super::agents::agents;
use super::checks;
use super::folder::same_name;
use super::installed::installed_from;
use super::list::{Install, in_store};
use super::marketplaces;
use super::notices;
use super::package::{self, Installed};
use super::pending::{self, Pending};
use super::removals;
use super::service::{Failure, Held, Inner, Plugins, Refused, Task};
use super::updates::{Blocked, Newer, is_far, newer};

/// The code of a job that found out late that the newer one cannot be installed.
const CANT_INSTALL: &str = "CANT_INSTALL";

/// What one round of checks found.
#[derive(Default, Clone)]
#[cfg_attr(test, derive(Debug, PartialEq))]
pub(super) struct Found {
    /// The ids of the marketplaces that were checked, or refreshed.
    pub succeeded: BTreeSet<String>,
    pub failed: Vec<NotChecked>,
}

#[derive(Clone)]
#[cfg_attr(test, derive(Debug, PartialEq))]
pub(super) struct NotChecked {
    /// Its id.
    pub marketplace: String,
    /// The name of one kept elsewhere; `None`: the marketplace itself.
    pub plugin: Option<String>,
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
    /// What the last batch that is over was told from.
    #[cfg(test)]
    pub last: Option<(Found, Vec<Looked>)>,
}

/// One look, and the jobs that came of it.
struct Batch {
    /// What the checks had found before it.
    found: Found,
    /// Whether a task works on it: it looks, and there are no jobs yet, or they are over, and it sees
    /// what became of them.
    is_worked_on: bool,
    plugins: Vec<InBatch>,
}

/// A plugin that was looked at.
struct InBatch {
    /// As the store had it then.
    marker: Marker,
    newer: Known,
    /// The ids of its jobs that are not over.
    jobs: Vec<String>,
    /// The id of its update, if there is one.
    update: Option<String>,
    /// How that ended.
    ended: Option<Ended>,
    /// What tries again what failed in the agents, for when the update does not get as far as them.
    again: Vec<Task>,
}

struct Ended {
    /// Whether the store has the new one, whatever happened in the agents.
    has_replaced: bool,
    why: Option<Failure>,
}

/// What became of a plugin that was looked at.
#[cfg_attr(test, derive(Debug, PartialEq))]
pub(super) struct Looked {
    /// Its name in the store.
    pub plugin: String,
    pub store: Store,
    /// The agents that are still to be brought to what the store has, or to what is set, but for the
    /// moves.
    pub behind: Vec<Behind>,
}

/// What became of a plugin in the store.
#[cfg_attr(test, derive(Debug, PartialEq))]
pub(super) enum Store {
    /// There is no newer one.
    Same,
    Replaced,
    NotReplaced {
        why: Failure,
        /// The id of the newer one's.
        content: Option<String>,
    },
    CantInstall {
        blocked: Install,
        extras: Vec<String>,
        /// Only to tell whether it is the same one as another time.
        id: String,
    },
    /// Kept elsewhere, and not looked into yet.
    Unknown,
}

/// An agent in which a plugin is still to become something.
#[cfg_attr(test, derive(Debug, PartialEq))]
pub(super) struct Behind {
    /// The agent's id.
    pub agent: String,
    pub name: String,
    pub why: String,
}

/// What there is to say of a plugin before anything is done.
enum Known {
    /// There is one to install, whose content has this id.
    Newer(Option<String>),
    /// There is nothing to do in the store.
    Settled(Store),
}

impl From<Newer> for Known {
    fn from(newer: Newer) -> Known {
        Known::Settled(match newer {
            Newer::There(there) => return Known::Newer(there.content),
            Newer::Nothing => Store::Same,
            Newer::Unchecked(..) => Store::Unknown,
            Newer::CantInstall(Blocked {
                why,
                extras,
                version,
                content,
            }) => Store::CantInstall {
                id: sha256_hex(&json!([why, extras, version, content]).to_string()),
                blocked: why,
                extras,
            },
        })
    }
}

/// What a look found of a plugin.
struct Seen {
    marker: Marker,
    newer: Known,
    tasks: Vec<Task>,
    /// See [`InBatch::again`].
    again: Vec<Task>,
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
        is_worked_on: true,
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
    let Some(seen) = with_shelf(&inner, see).await else {
        return;
    };
    let has_jobs = seen.iter().any(|seen| !seen.tasks.is_empty());
    ask_for(&inner, &mut inner.lock(), seen);
    working.is_done = true;
    if has_jobs {
        inner.publish(false);
    }
}

/// Runs `f`, which reads the store and the marketplaces, on a blocking thread; `None` when it
/// failed, which is in the log then.
async fn with_shelf<T: Send + 'static>(
    inner: &Arc<Inner>,
    f: impl FnOnce(&Inner) -> Result<T, String> + Send + 'static,
) -> Option<T> {
    let shelf = inner.read_shelf().await;
    let reader = inner.clone();
    let done = tokio::task::spawn_blocking(move || {
        let _shelf = shelf;
        f(&reader)
    });
    let done = done.await.map_err(|e| e.to_string()).flatten();
    done.inspect_err(|e| {
        inner.internal(e);
    })
    .ok()
}

/// What there is of each of the plugins that update themselves, and what to do. Blocks, with the
/// shelf held.
fn see(inner: &Inner) -> Result<Vec<Seen>, String> {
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
        let left = left.iter().filter(|row| same_name(&row.plugin, name));
        let again = left.map(|row| Task::Settle {
            marketplace: marketplace.clone(),
            plugin: name.clone(),
            agent: row.agent.clone(),
            is_auto: true,
        });
        let again: Vec<Task> = again.collect();
        let newer = newer(inner, &own)?;
        let (tasks, again) = match &newer {
            // This also does what is left to do in the agents, once the store has the new one.
            Newer::There(there) => {
                let update = Task::Update {
                    marketplace: marketplace.clone(),
                    plugin: name.clone(),
                    is_far: is_far(&there.entry),
                    is_auto: true,
                };
                (vec![update], again)
            }
            Newer::Nothing | Newer::Unchecked(..) | Newer::CantInstall(_) => (again, Vec::new()),
        };
        all.push(Seen {
            marker: own.marker.clone(),
            newer: newer.into(),
            tasks,
            again,
        });
    }
    Ok(all)
}

/// Whether what `row` says was tried, and is to be tried again unasked: not a move, at whose end the
/// user's own copy goes.
fn has_failed(row: &Pending) -> bool {
    row.own.is_none() && row.error.is_some()
}

/// Makes the jobs of the batch. A plugin a user has asked the same for is theirs, and not in it.
fn ask_for(inner: &Arc<Inner>, held: &mut Held, seen: Vec<Seen>) {
    let mut plugins = Vec::new();
    for Seen {
        marker,
        newer,
        tasks,
        again,
    } in seen
    {
        let mut jobs = Vec::new();
        let mut update = None;
        let mut is_the_users = false;
        for task in tasks {
            let is_update = matches!(task, Task::Update { .. });
            match inner.put_in_line(held, task) {
                Ok((id, _)) if held.is_auto(&id) => {
                    if is_update {
                        update = Some(id.clone());
                    }
                    jobs.push(id);
                }
                Ok(_) => is_the_users = true,
                Err(Refused::Stopping) => return,
                // Its marketplace is being removed, and so nothing of it is installed any more.
                Err(_) => is_the_users = true,
            }
        }
        if !is_the_users {
            plugins.push(InBatch {
                marker,
                newer,
                jobs,
                update,
                ended: None,
                again,
            });
        }
    }
    if let Some(batch) = &mut held.auto.batch {
        batch.plugins = plugins;
        batch.is_worked_on = false;
    }
    end_batch(inner, held);
}

/// The job `id` is over, and failed for the reason `why` if there is one. `changed` is
/// [`super::service::Run::changed`]. After an update that left the store as it was, what failed in the
/// agents is tried again: they can still get what the store has. Call it while the job still counts
/// as running: the new ones wait for it.
pub(super) fn job_ended(
    inner: &Arc<Inner>,
    held: &mut Held,
    id: &str,
    why: Option<&Failure>,
    changed: bool,
) {
    // Before the job leaves the batch, which would be over without the new ones.
    let is_its = |plugin: &&mut InBatch| plugin.update.as_deref() == Some(id);
    let batch = held.auto.batch.as_mut();
    let of_it = batch.and_then(|batch| batch.plugins.iter_mut().find(is_its));
    let again = of_it.map(|plugin| std::mem::take(&mut plugin.again));
    let mut jobs = Vec::new();
    for task in again.unwrap_or_default().into_iter().filter(|_| !changed) {
        // Refused only when the core stops. One that a user has asked for is waited for too.
        if let Ok((job, _)) = inner.put_in_line(held, task) {
            jobs.push(job);
        }
    }
    if let Some(batch) = &mut held.auto.batch {
        for plugin in &mut batch.plugins {
            plugin.jobs.retain(|job| job != id);
            if plugin.update.as_deref() == Some(id) {
                plugin.jobs.append(&mut jobs);
                plugin.ended = Some(Ended {
                    has_replaced: changed,
                    why: why.cloned(),
                });
            }
        }
    }
    end_batch(inner, held);
}

/// The plugin of the job `id` is not in the batch any more: it is a user's job now, or was not to be
/// done when its turn came. But for a job that comes after the plugin's update: how that ended is
/// still to be told, and the job is waited for whoever's it is.
pub(super) fn leave_out(inner: &Arc<Inner>, held: &mut Held, id: &str) {
    if let Some(batch) = &mut held.auto.batch {
        let has_it =
            |plugin: &InBatch| plugin.ended.is_none() && plugin.jobs.iter().any(|job| job == id);
        batch.plugins.retain(|plugin| !has_it(plugin));
    }
    end_batch(inner, held);
}

/// Has a task see what became of the batch when all its jobs are over. Not here: a job that ends
/// calls this with the lock held.
fn end_batch(inner: &Arc<Inner>, held: &mut Held) {
    let Some(batch) = &mut held.auto.batch else {
        return;
    };
    let is_over = batch.plugins.iter().all(|plugin| plugin.jobs.is_empty());
    if held.stopping || batch.is_worked_on || !is_over {
        return;
    }
    batch.is_worked_on = true;
    let plugins = std::mem::take(&mut batch.plugins);
    while held.tasks.try_join_next().is_some() {}
    held.tasks.spawn(finish(inner.clone(), plugins));
}

/// Keeps why the plugins of the batch could not be replaced, tells what there is to tell, and ends the
/// batch; looks again if that was asked for meanwhile.
async fn finish(inner: Arc<Inner>, plugins: Vec<InBatch>) {
    let mut working = Working {
        inner: inner.clone(),
        is_done: false,
    };
    let found = {
        let held = inner.lock();
        let batch = held.auto.batch.as_ref();
        batch.map(|batch| batch.found.clone()).unwrap_or_default()
    };
    // Looks for the agents' CLIs and folders: not with a lock held.
    let usable: Vec<String> = match agents(&inner, None).await {
        Ok(agents) => {
            let usable = agents.into_iter().filter(|agent| agent.view.available);
            usable.map(|agent| agent.view.id).collect()
        }
        Err(e) => {
            inner.internal(e);
            return;
        }
    };
    let kept = with_shelf(&inner, move |inner| {
        let db = &inner.settings.db;
        let installed = package::installed(&inner.store());
        let records = db.call_blocking(|c| Ok(registry::records(c)))?;
        let records = records.map_err(|e| e.to_string())?;
        let all = what_became(inner, &installed, &records, plugins)?;
        let (has_changed, told) = db.call_blocking(|c| {
            let tx = c.transaction()?;
            let mut has_changed = false;
            for Looked { plugin, store, .. } in &all {
                has_changed |= keep_error(&tx, plugin, store)?;
            }
            let over = notices::Over {
                now: inner.settings.clock.now(),
                work: &inner.work(),
                found: &found,
                looked: &all,
            };
            let told = [
                notices::updated(&tx, &installed, &records, &usable)?,
                notices::failed(&tx, &installed, &over)?,
            ];
            tx.commit()?;
            Ok((has_changed, told))
        })?;
        // After it is written: a core that stops in between tells it once less, and never twice.
        notices::send(inner, told);
        #[cfg(test)]
        {
            inner.lock().auto.last = Some((found, all));
        }
        Ok(has_changed)
    });
    let Some(has_changed) = kept.await else {
        return;
    };
    // The pages were told when the jobs ended, before this was written.
    if has_changed {
        inner.publish(true);
    }
    let mut held = inner.lock();
    held.auto.batch = None;
    working.is_done = true;
    start(&inner, &mut held);
}

/// What became of each plugin of a batch. Not of one that is not there any more, or is being removed,
/// nor of one that a user's job has replaced since. Blocks, with the shelf held.
fn what_became(
    inner: &Inner,
    installed: &[Installed],
    records: &[Record],
    plugins: Vec<InBatch>,
) -> Result<Vec<Looked>, String> {
    let read = inner.settings.db.call_blocking(|c| {
        let tx = c.transaction()?;
        let mut left = pending::all(&tx)?;
        left.retain(has_failed);
        Ok((left, removals::all(&tx)?))
    });
    let (left, removals) = read?;
    let behind = |plugin: &str| {
        let left = left.iter().filter(|row| same_name(&row.plugin, plugin));
        let behind = left.filter_map(|row| {
            let record = records.iter().find(|record| record.id == row.agent)?;
            Some(Behind {
                agent: row.agent.clone(),
                name: record.name.clone(),
                why: row.error.clone()?,
            })
        });
        behind.collect()
    };
    let mut became = Vec::new();
    for plugin in plugins {
        let name = &plugin.marker.plugin;
        let own = in_store(installed, name)
            .filter(|own| own.marker.marketplace == plugin.marker.marketplace);
        let is_going = removals.iter().any(|r| same_name(&r.plugin, name));
        let Some(own) = own.filter(|_| !is_going) else {
            continue;
        };
        let (known, why) = match plugin.ended {
            None => (plugin.newer, None),
            Some(ended) if ended.has_replaced => (Known::Settled(Store::Replaced), None),
            Some(_) if own.marker != plugin.marker => continue,
            Some(Ended { why: Some(why), .. }) if why.code != CANT_INSTALL => {
                (plugin.newer, Some(why))
            }
            // It was another one by then than when it was looked at.
            Some(ended) => (newer(inner, own)?.into(), ended.why),
        };
        let store = match (known, why) {
            (Known::Settled(store), _) => store,
            (Known::Newer(content), Some(why)) => Store::NotReplaced { why, content },
            // Newer than the job: the next look has it.
            (Known::Newer(_), None) => continue,
        };
        became.push(Looked {
            plugin: name.clone(),
            store,
            behind: behind(name),
        });
    }
    Ok(became)
}

/// Keeps why `plugin` could not be replaced, or forgets why it could not before; whether that
/// changed anything. Nothing is kept of one that was turned off meanwhile.
fn keep_error(c: &Connection, plugin: &str, store: &Store) -> rusqlite::Result<bool> {
    let why = match store {
        Store::NotReplaced { why, .. } => why,
        Store::Same | Store::Replaced | Store::CantInstall { .. } => {
            return forget_error(c, plugin);
        }
        Store::Unknown => return Ok(false),
    };
    let changed = c.execute(
        "INSERT INTO plugin_auto (plugin, error) VALUES (?1, ?2)
         ON CONFLICT (plugin) DO UPDATE SET error = excluded.error
         WHERE plugin_auto.is_on = 1 AND plugin_auto.error IS NOT excluded.error",
        params![plugin, json!(why).to_string()],
    )?;
    Ok(changed > 0)
}

/// The store has the newer `plugin`, or there is none any more; whether anything was kept.
pub(super) fn forget_error(c: &Connection, plugin: &str) -> rusqlite::Result<bool> {
    let sql = "UPDATE plugin_auto SET error = NULL WHERE plugin = ?1 AND error IS NOT NULL";
    Ok(c.execute(sql, [plugin])? > 0)
}

/// Why the last automatic update could not replace a plugin in the store, by its name:
/// `{"code": …, "message": …}`.
pub(super) fn errors(c: &Connection) -> rusqlite::Result<Vec<(String, Value)>> {
    let mut rows = c.prepare("SELECT plugin, error FROM plugin_auto WHERE error IS NOT NULL")?;
    let read = |r: &rusqlite::Row| Ok((r.get(0)?, r.get::<_, String>(1)?));
    let mut errors = Vec::new();
    for row in rows.query_map([], read)? {
        let (plugin, error) = row?;
        if let Ok(error) = serde_json::from_str(&error) {
            errors.push((plugin, error));
        }
    }
    Ok(errors)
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

/// Whether that changed anything. Why it could not be updated is forgotten: turned off, that says
/// nothing any more. So is what [`super::notices`] keeps of its failures when it is turned off.
pub(super) fn set(c: &Connection, plugin: &str, on: bool) -> rusqlite::Result<bool> {
    let changed = c.execute(
        "INSERT INTO plugin_auto (plugin, is_on)
         SELECT ?1, ?2
         WHERE ?2 = 0 OR EXISTS (SELECT 1 FROM plugin_auto WHERE plugin = ?1)
         ON CONFLICT (plugin) DO UPDATE
         SET is_on = excluded.is_on, error = NULL,
             failing_since = CASE WHEN excluded.is_on THEN failing_since END,
             told = CASE WHEN excluded.is_on THEN told ELSE '[]' END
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
