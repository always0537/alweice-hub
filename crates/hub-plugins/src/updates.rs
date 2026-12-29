//! Updating an installed plugin (PRD-55): the store gets what the marketplace has now, and then
//! every agent that has the plugin is brought to that, on or off as is set for it. What a project
//! has set is not touched.
//!
//! What each agent is to become is written down before anything changes, and [`super::settle`]
//! does it: an update that is cut off can be gone on with.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use hub_agent_base::plugins::Marker;

use super::agents::{Asked, ask_agents};
use super::auto;
use super::errors;
use super::inspect::Found;
use super::installed::{
    Ready, Wanted, as_it_is_now, because, check_of, download, failure, find_entry, installed_from,
    installed_here, origin, rebuild_index, wanted,
};
use super::list::{self, Checked, Content, Install, content_of};
use super::market::{Entry, Source};
use super::marketplaces::Row;
use super::notices::{self, Owed};
use super::package::{self, Installed, NotReplaced};
use super::pending::{self, Pending};
use super::removals::refuse_marked;
use super::service::{AgentFailure, Failure, Inner, Plugins, Refused, Run, Task, in_time};
use super::settings::{self, Setting};
use super::settle::{self, settle_each};

const IN_USE: &str =
    "Some of its files are in use. End the conversations that use it, then try again.";

/// What the marketplace has in place of an installed plugin.
pub(super) enum Newer {
    Nothing,
    /// It is kept elsewhere, and nobody has looked since the marketplace was downloaded.
    Unchecked(Row, Entry),
    CantInstall(Blocked),
    There(There),
}

/// One that can be installed.
pub(super) struct There {
    row: Row,
    pub entry: Entry,
    /// Its [`package::content_id`].
    pub content: Option<String>,
}

/// A newer one that cannot be installed.
pub(super) struct Blocked {
    pub why: Install,
    pub extras: Vec<String>,
    pub version: Option<String>,
    /// See [`list::blocked_id`].
    pub content: Option<String>,
}

impl Plugins {
    /// Starts updating the installed plugin `name` in every agent; the id of the job.
    pub(crate) async fn update(&self, name: String) -> Result<String, Refused> {
        let own = self.installed_plugin(name).await?;
        refuse_marked(&self.0, &own.marker.plugin).await?;
        let shelf = self.0.read_shelf().await;
        let inner = self.0.clone();
        let found = tokio::task::spawn_blocking(move || {
            let _shelf = shelf;
            let newer = newer(&inner, &own)?;
            Ok::<_, String>((own.marker, newer))
        });
        let found = found.await.map_err(|e| Refused::Internal(e.to_string()))?;
        let (marker, newer) = found.map_err(Refused::Internal)?;
        let Marker {
            marketplace,
            plugin,
            ..
        } = marker;
        let task = Task::Update {
            marketplace,
            plugin,
            is_far: matches!(&newer, Newer::There(there) if is_far(&there.entry)),
            is_auto: false,
        };
        // Once the store has the new one there is no newer one, but the job goes on.
        if let Some(job) = self.unfinished(&task) {
            return Ok(job);
        }
        match newer {
            Newer::Nothing | Newer::Unchecked(..) => Err(Refused::NoUpdate),
            Newer::CantInstall(_) => Err(Refused::CantInstall),
            Newer::There(..) => self.enqueue(task),
        }
    }

    /// Starts bringing the agent with the id `agent` to what the store has of the installed
    /// plugin `name`, on or off as is set for it; the id of the job. Poll this on a Tokio worker: it
    /// runs the agent's CLI.
    pub(crate) async fn settle(&self, name: String, agent: String) -> Result<String, Refused> {
        let _turn = self.0.turn_of(&agent).lock_owned().await;
        let Marker {
            marketplace,
            plugin,
            ..
        } = self.installed_plugin(name).await?.marker;
        refuse_marked(&self.0, &plugin).await?;
        let asked = ask_agents(&self.0, Some(&agent)).await;
        let Some(asked) = asked.map_err(Refused::Internal)?.pop() else {
            return Err(Refused::NotFound);
        };
        if asked.driver.is_none() {
            return Err(Refused::Unavailable(asked.view.reason.unwrap_or_default()));
        }
        if let Some(why) = asked.view.error {
            let (id, name) = (agent.clone(), plugin.clone());
            let row = self
                .0
                .settings
                .db
                .call(move |c| pending::find(c, &id, &name));
            // Without it nobody can tell whether the plugin is to be on.
            if row.await.map_err(Refused::Internal)?.is_none() {
                return Err(Refused::Unavailable(why));
            }
        }
        self.enqueue(Task::Settle {
            marketplace,
            plugin,
            agent,
            is_auto: false,
        })
    }
}

pub(super) fn is_far(entry: &Entry) -> bool {
    matches!(entry.source, Source::Git { .. })
}

/// Blocks, with the shelf held.
pub(super) fn newer(inner: &Inner, own: &Installed) -> Result<Newer, String> {
    let Marker {
        marketplace,
        plugin,
        ..
    } = &own.marker;
    let Some((row, entry)) = find_entry(inner, marketplace, plugin)? else {
        return Ok(Newer::Nothing);
    };
    let check = check_of(inner, &row, &entry)?;
    if is_far(&entry) && !check.as_ref().is_some_and(Checked::is_whole) {
        return Ok(Newer::Unchecked(row, entry));
    }
    let content = content_of(inner, &row, &entry, check.as_ref());
    let update = list::update(inner, &row, &entry, check.as_ref(), &content, own);
    let Some(update) = update else {
        return Ok(Newer::Nothing);
    };
    Ok(match update.blocked {
        Some(why) => Newer::CantInstall(Blocked {
            why,
            extras: update.extras,
            version: update.version,
            content: list::blocked_id(inner, &row, &entry, check.as_ref(), plugin),
        }),
        None => Newer::There(There {
            row,
            entry,
            content: update.content,
        }),
    })
}

/// What is left to do once the store has the new one.
#[derive(Default)]
struct Rest {
    /// The ids of the agents to settle.
    agents: Vec<String>,
    /// The agents nobody can tell the state of.
    failures: Vec<AgentFailure>,
}

/// The job that updates `plugin` of the marketplace with the id `marketplace`. Only getting it
/// into the store has the time limit of a job: each agent has one of its own. `is_auto`: no user
/// asked for it. Then a move that was not finished stays as it is, and an agent whose plugins cannot
/// be read is written down when it is known what is set for it, to be tried again.
pub(super) async fn update(
    run: &Run,
    marketplace: &str,
    plugin: &str,
    is_auto: bool,
) -> Result<(), Failure> {
    let inner = &run.inner;
    let rest: Arc<Mutex<Rest>> = Arc::default();
    let packed = pack_newer(run, marketplace, plugin, is_auto, &rest);
    in_time(inner, &run.work, &run.changed, packed).await?;
    let Rest {
        agents,
        mut failures,
    } = std::mem::take(&mut *rest.lock().unwrap_or_else(|p| p.into_inner()));
    // Packing has just written the store's index, which the agents read.
    failures.extend(settle_each(inner, &agents, plugin).await);
    Failure::in_agents(failures)
}

/// The job that brings `plugin` in the agent with the id `agent` to what the store has, for what
/// was left undone, or an agent that could not be used at the time. Only seeing how the agent has
/// the plugin has the time limit of a job.
pub(super) async fn settle(
    run: &Run,
    marketplace: &str,
    plugin: &str,
    agent: &str,
) -> Result<(), Failure> {
    let inner = &run.inner;
    let written = write_down(inner, marketplace, plugin, agent);
    in_time(inner, &run.work, &run.changed, written).await?;
    settle_one(inner, plugin, agent).await
}

/// The job that tries again what failed in the agent with the id `agent`, unasked: nothing when
/// that is done by now, or has become a move.
pub(super) async fn settle_again(
    inner: &Arc<Inner>,
    plugin: &str,
    agent: &str,
) -> Result<(), Failure> {
    let (id, name) = (agent.to_string(), plugin.to_string());
    let db = &inner.settings.db;
    let row = db.call(move |c| pending::find(c, &id, &name)).await;
    match row.map_err(|e| inner.internal(e))? {
        Some(row) if row.own.is_none() => settle_one(inner, plugin, agent).await,
        _ => Ok(()),
    }
}

/// Writes down that the agent is to have `plugin` as is set for it, or as it has it now when nothing
/// is, unless something is written already: that can be what an update left halfway. Not when the job is asked for:
/// one before it can still switch the plugin.
async fn write_down(
    inner: &Arc<Inner>,
    marketplace: &str,
    plugin: &str,
    agent: &str,
) -> Result<(), Failure> {
    let Some(there) = installed_from(inner, marketplace, plugin).await? else {
        return Err(because(&format!("{plugin} is not installed any more.")));
    };
    let db = &inner.settings.db;
    let (id, name) = (agent.to_string(), plugin.to_string());
    let read = db.call(move |c| {
        let row = pending::find(c, &id, &name)?;
        Ok((row, settings::find(c, &id, &name)?))
    });
    let (row, set) = read.await.map_err(|e| inner.internal(e))?;
    if row.is_some() {
        return Ok(());
    }
    let asked = ask_agents(inner, Some(agent)).await;
    let Some(asked) = asked.map_err(|e| inner.internal(e))?.pop() else {
        return Err(because("This agent is not in the Hub any more."));
    };
    let why = asked.view.error.clone();
    let (Some(driver), None) = (&asked.driver, &why) else {
        let why = why.or_else(|| asked.view.reason.clone());
        return Failure::in_agents(vec![failure(&asked, why.unwrap_or_default())]);
    };
    let ours = asked.plugin(plugin, true);
    let is_on = set.unwrap_or_else(|| ours.is_some_and(|own| own.enabled));
    let row = Pending {
        agent: agent.to_string(),
        plugin: plugin.to_string(),
        is_on: is_on && driver.get().usable(&there.mcp),
        own: None,
        had_ours: ours.is_some(),
        error: None,
    };
    let added = db.call(move |c| pending::add(c, &row)).await;
    added.map_err(|e| inner.internal(e))
}

async fn settle_one(inner: &Arc<Inner>, plugin: &str, agent: &str) -> Result<(), Failure> {
    rebuild_index(inner).await?;
    Failure::in_agents(settle_each(inner, &[agent.to_string()], plugin).await)
}

/// Before `plugin` is turned on or off in the agent: does what is still to be done there, with
/// the plugin ending as its user wants it now.
pub(super) async fn settle_first(
    inner: &Arc<Inner>,
    plugin: &str,
    agent: &str,
    on: bool,
) -> Result<(), Failure> {
    let (id, name) = (agent.to_string(), plugin.to_string());
    let db = &inner.settings.db;
    let is_left = db.call(move |c| pending::set_on(c, &id, &name, on)).await;
    match is_left.map_err(|e| inner.internal(e))? {
        true => settle_one(inner, plugin, agent).await,
        false => Ok(()),
    }
}

/// The first job of a core that started: everything that was left undone, once.
pub(super) async fn go_on(inner: &Arc<Inner>) -> Result<(), Failure> {
    rebuild_index(inner).await?;
    let left = inner.settings.db.call(|c| pending::all(c)).await;
    let mut failures: Vec<AgentFailure> = Vec::new();
    for row in left.map_err(|e| inner.internal(e))? {
        if let Err(failed) = settle::settle(inner, &row.agent, &row.plugin).await
            // Each row has its own reason.
            && !failures.iter().any(|there| there.agent == failed.agent)
        {
            failures.push(failed);
        }
    }
    Failure::in_agents(failures)
}

/// Puts what the marketplace has now in the store; nothing when that is there already.
async fn pack_newer(
    run: &Run,
    marketplace: &str,
    plugin: &str,
    is_auto: bool,
    rest: &Arc<Mutex<Rest>>,
) -> Result<(), Failure> {
    let inner = &run.inner;
    loop {
        let shelf = inner.read_shelf().await;
        let reader = inner.clone();
        let (from, name) = (marketplace.to_string(), plugin.to_string());
        let found = inner.blocking(move || {
            let _shelf = shelf;
            let own = installed_here(&reader, &from, &name)?;
            match newer(&reader, &own).map_err(|e| reader.internal(e))? {
                Newer::Nothing => Ok(None),
                Newer::CantInstall(_) => Err(errors::cant_install_plugin().into()),
                Newer::Unchecked(row, entry) | Newer::There(There { row, entry, .. }) => {
                    wanted(&reader, row, entry).map(Some)
                }
            }
        });
        let ready = match found.await?? {
            None => return Ok(()),
            Some(Wanted::Here(ready)) => ready,
            Some(Wanted::Far(row, entry)) => download(run, row, entry, plugin).await?,
        };
        run.updating();

        let asked = ask_agents(inner, None).await;
        let asked = asked.map_err(|e| inner.internal(e))?;
        let shelf = inner.write_shelf().await;
        let (packer, name) = (inner.clone(), plugin.to_string());
        let (rest, changed) = (rest.clone(), run.changed.clone());
        let packed = inner.blocking(move || {
            let _shelf = shelf;
            replace(&packer, &name, ready, &asked, is_auto, &rest, &changed)
        });
        if packed.await?? {
            return Ok(());
        }
    }
}

/// Writes down what each of the agents `asked` is to become, and replaces `plugin` in the store.
/// `false` when it has to be prepared again. After an error everything is as it was. Blocks, with
/// the shelf held for writing: all of it is done, or nothing, also when the job is dropped.
fn replace(
    inner: &Inner,
    plugin: &str,
    ready: Ready,
    asked: &[Asked],
    is_auto: bool,
    rest: &Mutex<Rest>,
    changed: &AtomicBool,
) -> Result<bool, Failure> {
    let Some(ready) = as_it_is_now(inner, ready)? else {
        return Ok(false);
    };
    let own = installed_here(inner, &ready.row.id, plugin)?;
    let Ready {
        row,
        entry,
        dir,
        found,
        commit,
    } = &ready;
    // What was just downloaded, not what the database has: that goes with the marketplace's
    // commit, which can be another one by now.
    let check = is_far(entry).then(|| Checked::new(dir, entry, plugin, found, commit.clone()));
    let content = Ok(Content::from(&**found));
    let new = match list::update(inner, row, entry, check.as_ref(), &content, &own) {
        None => return Ok(true),
        Some(update) if update.blocked.is_some() => {
            return Err(errors::cant_install_plugin().into());
        }
        Some(update) => update.content,
    };

    let db = &inner.settings.db;
    let written = db.call_blocking(|c| {
        let tx = c.transaction()?;
        let before = pending::of_plugin(&tx, plugin)?;
        let owed_before = notices::owed(&tx, plugin)?;
        let set = settings::all(&tx)?;
        for new in to_write(plugin, found, asked, &set) {
            pending::add(&tx, &new)?;
        }
        if is_auto {
            for new in unreadable(plugin, found, asked, &set) {
                pending::add(&tx, &new)?;
            }
        }
        for agent in asked {
            if is_auto && is_moving(&before, &agent.view.id) {
                continue;
            }
            if agent
                .driver
                .as_ref()
                .is_some_and(|d| !d.get().usable(&found.mcp))
            {
                pending::set_on(&tx, &agent.view.id, plugin, false)?;
            }
        }
        let now = pending::of_plugin(&tx, plugin)?;
        // A user's own update is not told, nor what was not told before it.
        let owed = new.filter(|_| is_auto).map(|content| {
            let untold = owed_before.clone();
            let untold = untold.filter(|owed| own.marker.content.as_ref() == Some(&owed.content));
            let mut off = untold.map(|owed| owed.off).unwrap_or_default();
            for agent in turned_off(plugin, found, asked, &set, &before, &now) {
                if !off.contains(&agent) {
                    off.push(agent);
                }
            }
            Owed { content, off }
        });
        notices::owe(&tx, plugin, owed.as_ref())?;
        tx.commit()?;
        Ok((before, owed_before, now))
    });
    let (before, owed_before, now) = written.map_err(|e| inner.internal(e))?;
    let origin = origin(inner, &ready, plugin);
    let (store, market) = (inner.store(), &inner.market);
    if let Err(why) = package::replace(dir, entry, found, &store, market, &origin) {
        let restored = db.call_blocking(|c| {
            let tx = c.transaction()?;
            pending::restore(&tx, plugin, &before)?;
            notices::owe(&tx, plugin, owed_before.as_ref())?;
            tx.commit()
        });
        if let Err(e) = restored {
            inner.internal(e);
        }
        return Err(match why {
            NotReplaced::InUse => Failure::new("IN_USE", IN_USE),
            NotReplaced::Failed(why) => because(&why),
        });
    }
    let mut left = what_is_left(found, asked, &now);
    if is_auto {
        left.agents.retain(|agent| !is_moving(&now, agent));
    }
    *rest.lock().unwrap_or_else(|p| p.into_inner()) = left;
    changed.store(true, Ordering::SeqCst);
    // It is updated all the same.
    if let Err(e) = db.call_blocking(|c| auto::forget_error(c, plugin)) {
        inner.internal(e);
    }
    Ok(true)
}

/// What each agent is to become, but for those that have the new one as soon as the store does.
fn to_write(plugin: &str, found: &Found, asked: &[Asked], set: &[Setting]) -> Vec<Pending> {
    let mut rows = Vec::new();
    for agent in asked {
        let Some(driver) = agent.driver.as_ref().filter(|_| agent.view.error.is_none()) else {
            continue;
        };
        let driver = driver.get();
        let ours = agent.plugin(plugin, true);
        let was_on = ours.is_some_and(|own| own.enabled);
        let is_on = settings::is_on(set, &agent.view.id, plugin).unwrap_or(was_on);
        let usable = driver.usable(&found.mcp);
        let is_needed = match ours {
            Some(_) => driver.keeps_copy() || is_on != was_on || (is_on && !usable),
            // A project can have it on all the same.
            None => driver.uses_folders() && agent.plugin(plugin, false).is_none(),
        };
        if is_needed {
            rows.push(Pending {
                agent: agent.view.id.clone(),
                plugin: plugin.to_string(),
                is_on: is_on && usable,
                own: None,
                had_ours: ours.is_some(),
                error: None,
            });
        }
    }
    rows
}

/// What each of the agents whose plugins cannot be read is to become, when that is set and it does not
/// have the new one as soon as the store does: those [`what_is_left`] says failed, if nothing is
/// written.
fn unreadable(plugin: &str, found: &Found, asked: &[Asked], set: &[Setting]) -> Vec<Pending> {
    let rows = asked.iter().filter_map(|agent| {
        agent.view.error.as_ref()?;
        let driver = agent.driver.as_ref()?.get();
        let usable = driver.usable(&found.mcp);
        if !driver.keeps_copy() && usable {
            return None;
        }
        let is_on = settings::is_on(set, &agent.view.id, plugin)?;
        Some(Pending {
            agent: agent.view.id.clone(),
            plugin: plugin.to_string(),
            is_on: is_on && usable,
            own: None,
            had_ours: false,
            error: None,
        })
    });
    rows.collect()
}

/// The ids of the agents where the new one turns the plugin off, as they do not load one of its MCP
/// servers. `before` and `now` are the rows there were, and are.
fn turned_off(
    plugin: &str,
    found: &Found,
    asked: &[Asked],
    set: &[Setting],
    before: &[Pending],
    now: &[Pending],
) -> Vec<String> {
    let is_turned_off = |agent: &&Asked| {
        let id = &agent.view.id;
        let driver = agent.driver.as_ref();
        let is_changed = now.iter().any(|row| row.agent == *id && row.own.is_none());
        if !is_changed || driver.is_none_or(|driver| driver.get().usable(&found.mcp)) {
            return false;
        }
        // What an earlier update was still to do there says more than what is set.
        let left = before.iter().find(|row| row.agent == *id);
        let was_on = left.map(|row| row.is_on);
        was_on
            .or_else(|| settings::is_on(set, id, plugin))
            .unwrap_or_else(|| agent.plugin(plugin, true).is_some_and(|own| own.enabled))
    };
    let off = asked.iter().filter(is_turned_off);
    off.map(|agent| agent.view.id.clone()).collect()
}

/// Whether the user's own copy is still to go in the agent with the id `agent`.
fn is_moving(rows: &[Pending], agent: &str) -> bool {
    let mut rows = rows.iter();
    rows.any(|row| row.agent == agent && row.own.is_some())
}

/// Which of the agents to settle by the rows there are `now`. One that cannot be used is left for
/// when it can: the list says that it is old then.
fn what_is_left(found: &Found, asked: &[Asked], now: &[Pending]) -> Rest {
    let mut rest = Rest::default();
    for agent in asked {
        let Some(driver) = &agent.driver else {
            continue;
        };
        let driver = driver.get();
        if now.iter().any(|row| row.agent == agent.view.id) {
            rest.agents.push(agent.view.id.clone());
        } else if let Some(why) = &agent.view.error
            && (driver.keeps_copy() || !driver.usable(&found.mcp))
        {
            rest.failures.push(failure(agent, why.clone()));
        }
    }
    rest
}
