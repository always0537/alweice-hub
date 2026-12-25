//! Updating an installed plugin (PRD-55): the store gets what the marketplace has now, and then
//! every agent that has the plugin is brought to that, on or off as it was. What a project has
//! set is not touched.
//!
//! What each agent is to become is written down before anything changes, and [`super::settle`]
//! does it: an update that is cut off can be gone on with.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use hub_agent::plugins::Marker;

use super::agents::{Asked, ask_agents};
use super::inspect::Found;
use super::installed::{
    Ready, Wanted, as_it_is_now, because, check_of, download, failure, find_entry, origin, wanted,
};
use super::list::{self, Checked, Content, content_of, in_store};
use super::market::{Entry, Source};
use super::marketplaces::Row;
use super::package::{self, Installed, NotReplaced};
use super::pending::{self, Pending};
use super::service::{AgentFailure, Failure, Inner, Plugins, Refused, Run, Task, in_time};
use super::settle::settle_each;
use crate::error::ApiError;

const IN_USE: &str =
    "Some of its files are in use. End the conversations that use it, then try again.";

/// What the marketplace has in place of an installed plugin.
enum Newer {
    Nothing,
    /// It is kept elsewhere, and nobody has looked since the marketplace was downloaded.
    Unchecked(Row, Entry),
    CantInstall,
    There(Row, Entry),
}

impl Plugins {
    /// Starts updating the installed plugin `name` in every agent; the id of the job.
    pub(crate) async fn update(&self, name: String) -> Result<String, Refused> {
        let own = self.installed_plugin(name).await?;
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
            is_far: matches!(&newer, Newer::There(_, entry) if is_far(entry)),
        };
        // Once the store has the new one there is no newer one, but the job goes on.
        if let Some(job) = self.unfinished(&task) {
            return Ok(job);
        }
        match newer {
            Newer::Nothing | Newer::Unchecked(..) => Err(Refused::NoUpdate),
            Newer::CantInstall => Err(Refused::CantInstall),
            Newer::There(..) => self.enqueue(task),
        }
    }
}

fn is_far(entry: &Entry) -> bool {
    matches!(entry.source, Source::Git { .. })
}

/// Blocks, with the shelf held.
fn newer(inner: &Inner, own: &Installed) -> Result<Newer, String> {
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
    Ok(match update {
        None => Newer::Nothing,
        Some(update) if !update.can_install() => Newer::CantInstall,
        Some(_) => Newer::There(row, entry),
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
/// into the store has the time limit of a job: each agent has one of its own.
pub(super) async fn update(run: &Run, marketplace: &str, plugin: &str) -> Result<(), Failure> {
    let inner = &run.inner;
    let rest: Arc<Mutex<Rest>> = Arc::default();
    let packed = pack_newer(run, marketplace, plugin, &rest);
    in_time(inner, &run.work, &run.changed, packed).await?;
    let Rest {
        agents,
        mut failures,
    } = std::mem::take(&mut *rest.lock().unwrap_or_else(|p| p.into_inner()));
    // Packing has just written the store's index, which the agents read.
    failures.extend(settle_each(inner, &agents, plugin).await);
    Failure::in_agents(failures)
}

/// Puts what the marketplace has now in the store; nothing when that is there already.
async fn pack_newer(
    run: &Run,
    marketplace: &str,
    plugin: &str,
    rest: &Arc<Mutex<Rest>>,
) -> Result<(), Failure> {
    let inner = &run.inner;
    loop {
        let shelf = inner.read_shelf().await;
        let reader = inner.clone();
        let (from, name) = (marketplace.to_string(), plugin.to_string());
        let found = inner.blocking(move || {
            let _shelf = shelf;
            let own = own(&reader, &from, &name)?;
            match newer(&reader, &own).map_err(|e| reader.internal(e))? {
                Newer::Nothing => Ok(None),
                Newer::CantInstall => Err(ApiError::cant_install_plugin().into()),
                Newer::Unchecked(row, entry) | Newer::There(row, entry) => {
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
            replace(&packer, &name, ready, &asked, &rest, &changed)
        });
        if packed.await?? {
            return Ok(());
        }
    }
}

/// The installed `plugin` of the marketplace with the id `marketplace`. Blocks.
fn own(inner: &Inner, marketplace: &str, plugin: &str) -> Result<Installed, Failure> {
    in_store(&package::installed(&inner.store()), plugin)
        .filter(|own| own.marker.marketplace == marketplace)
        .cloned()
        .ok_or_else(|| because(&format!("{plugin} is not installed any more.")))
}

/// Writes down what each of the agents `asked` is to become, and replaces `plugin` in the store.
/// `false` when it has to be prepared again. After an error everything is as it was. Blocks, with
/// the shelf held for writing: all of it is done, or nothing, also when the job is dropped.
fn replace(
    inner: &Inner,
    plugin: &str,
    ready: Ready,
    asked: &[Asked],
    rest: &Mutex<Rest>,
    changed: &AtomicBool,
) -> Result<bool, Failure> {
    let Some(ready) = as_it_is_now(inner, ready)? else {
        return Ok(false);
    };
    let own = own(inner, &ready.row.id, plugin)?;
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
    match list::update(inner, row, entry, check.as_ref(), &content, &own) {
        None => return Ok(true),
        Some(update) if !update.can_install() => {
            return Err(ApiError::cant_install_plugin().into());
        }
        Some(_) => {}
    }

    let db = &inner.settings.db;
    let written = db.call_blocking(|c| {
        let tx = c.transaction()?;
        let before = pending::of_plugin(&tx, plugin)?;
        for new in to_write(plugin, found, asked) {
            pending::add(&tx, &new)?;
        }
        for agent in asked {
            if agent
                .driver
                .as_ref()
                .is_some_and(|d| !d.get().usable(&found.mcp))
            {
                pending::set_on(&tx, &agent.view.id, plugin, false)?;
            }
        }
        let now = pending::of_plugin(&tx, plugin)?;
        tx.commit()?;
        Ok((before, now))
    });
    let (before, now) = written.map_err(|e| inner.internal(e))?;
    let origin = origin(inner, &ready, plugin);
    let (store, market) = (inner.store(), &inner.market);
    if let Err(why) = package::replace(dir, entry, found, &store, market, &origin) {
        let restored = db.call_blocking(|c| pending::restore(c, plugin, &before));
        if let Err(e) = restored {
            inner.internal(e);
        }
        return Err(match why {
            NotReplaced::InUse => Failure::new("IN_USE", IN_USE),
            NotReplaced::Failed(why) => because(&why),
        });
    }
    *rest.lock().unwrap_or_else(|p| p.into_inner()) = what_is_left(found, asked, &now);
    changed.store(true, Ordering::SeqCst);
    Ok(true)
}

/// What each agent is to become, but for those that have the new one as soon as the store does.
fn to_write(plugin: &str, found: &Found, asked: &[Asked]) -> Vec<Pending> {
    let mut rows = Vec::new();
    for agent in asked {
        let Some(driver) = agent.driver.as_ref().filter(|_| agent.view.error.is_none()) else {
            continue;
        };
        let driver = driver.get();
        let ours = agent.plugin(plugin, true);
        let is_on = ours.is_some_and(|own| own.enabled);
        let usable = driver.usable(&found.mcp);
        let is_needed = match ours {
            Some(_) => driver.keeps_copy() || (is_on && !usable),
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
