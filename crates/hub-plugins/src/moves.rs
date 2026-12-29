//! Moving a plugin users installed in their agents themselves to the Hub (PRD-55): the store
//! gets it when it does not have it yet, and then the Hub's copy takes the place of the user's
//! own in each of the agents asked for, on or off as it was. A plugin that is new in the store is
//! then installed in the other agents too, turned on (PRD-63).
//!
//! As for an update, what each agent is to become is written down before the first one is
//! changed, and [`super::settle`] does it. When it is moved in none, the others do not get it
//! either; but a start that goes on after a stop installs it there whatever became of the move:
//! the user has agreed to that.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use hub_agent_base::quota::mask;
use rusqlite::Connection;
use serde_json::Value;

use super::agents::{Asked, ask_agents};
use super::auto;
use super::backups;
use super::errors;
use super::installed::{
    Ready, as_it_is_now, because, check_of, failure, find_entry, installed_here, not_offered,
    pack_with_folders, prepare, rebuild_index, take_out,
};
use super::list::{Install, content_of, in_store, installable};
use super::market::Source;
use super::marketplaces;
use super::outside;
use super::own_copies::{Blocked, OwnCopy, Target, others, own_copy};
use super::package;
use super::pending::{self, Pending};
use super::projects;
use super::removals::refuse_marked;
use super::service::{AgentFailure, Failure, Inner, Plugins, Refused, Run, Task, in_time};
use super::settings::{self, Setting};
use super::settle::{OTHER_HUB, settle_each};

pub(super) const NOT_THERE: &str = "Your own copy is not installed any more.";
pub(super) const NO_AGENT: &str = "This agent is not in the Hub any more.";

/// The plugin a request is about.
struct Offer {
    name: String,
    /// The name of its marketplace.
    from: String,
    /// `None` when nobody knows its servers yet.
    mcp: Option<BTreeMap<String, Value>>,
    is_far: bool,
    /// Why the Hub cannot have it.
    refused: Option<Refused>,
}

impl Plugins {
    /// Starts moving `plugin` of the marketplace with the id `marketplace` to the Hub in those of
    /// `agents` (their ids) that have a copy of the user's own; the id of the job. With `project`,
    /// the key of one, it is the copy the only one of `agents` has for that project alone. Poll this
    /// on a Tokio worker: it runs the agents' CLIs.
    pub(crate) async fn move_to_hub(
        &self,
        marketplace: String,
        plugin: String,
        mut agents: Vec<String>,
        project: Option<String>,
    ) -> Result<String, Refused> {
        let place = match &project {
            Some(key) => Some(self.0.place(key).ok_or(Refused::NotFound)?),
            None => None,
        };
        let shelf = self.0.read_shelf().await;
        let (inner, id) = (self.0.clone(), marketplace.clone());
        let offer = tokio::task::spawn_blocking(move || {
            let _shelf = shelf;
            offer(&inner, &id, &plugin)
        });
        let offer = offer.await.map_err(|e| Refused::Internal(e.to_string()))?;
        let offer = offer.map_err(Refused::Internal)?.ok_or(Refused::NotFound)?;

        // One of another marketplace is not the one that is being removed.
        if offer.refused != Some(Refused::SameName) {
            refuse_marked(&self.0, &offer.name).await?;
        }

        agents.sort();
        agents.dedup();
        let task = Task::Move {
            marketplace,
            plugin: offer.name.clone(),
            agents: agents.clone(),
            project,
            is_far: offer.is_far,
        };
        // Once it has begun there is less to move, but the job goes on.
        if let Some(job) = self.unfinished(&task) {
            return Ok(job);
        }
        if let (Some(place), Some(agent)) = (&place, agents.first()) {
            // Whatever else stands in the way is among the reasons it is listed with.
            let (from, name) = (task.marketplace().unwrap_or_default(), &offer.name);
            let copy = outside::movable_copy(&self.0, agent, place, from, name).await;
            return match copy.map_err(Refused::Internal)? {
                Ok(_) => self.enqueue(task),
                Err(_) => Err(Refused::NothingToMove),
            };
        }
        if let Some(refused) = offer.refused {
            return Err(refused);
        }
        let target = Target {
            name: &offer.name,
            from: &offer.from,
            mcp: offer.mcp.as_ref(),
        };
        let asked = ask_agents(&self.0, None).await;
        let asked = asked.map_err(Refused::Internal)?;
        if !agents.iter().any(|id| movable(&asked, id, &target).is_ok()) {
            return Err(Refused::NothingToMove);
        }
        self.enqueue(task)
    }
}

/// `None` when there is no such marketplace, or it has no such plugin. Blocks, with the shelf
/// held.
fn offer(inner: &Inner, marketplace: &str, plugin: &str) -> Result<Option<Offer>, String> {
    let Some(from) = name_of(inner, marketplace)? else {
        return Ok(None);
    };
    let installed = package::installed(&inner.store());
    let there = in_store(&installed, plugin);
    if let Some(own) = there.filter(|there| there.marker.marketplace == marketplace) {
        return Ok(Some(Offer {
            name: own.marker.plugin.clone(),
            from,
            mcp: Some(own.mcp.clone()),
            is_far: false,
            refused: None,
        }));
    }
    let Some((row, entry)) = find_entry(inner, marketplace, plugin)? else {
        return Ok(None);
    };
    let check = check_of(inner, &row, &entry)?;
    let content = content_of(inner, &row, &entry, check.as_ref());
    let refused = match installable(&content, there.is_some()) {
        // What cannot be known before it is downloaded is for the job to say.
        Install::Yes | Install::Unchecked => None,
        Install::SameName => Some(Refused::SameName),
        _ => Some(Refused::CantInstall),
    };
    Ok(Some(Offer {
        name: entry.name,
        from,
        mcp: content.ok().map(|content| content.mcp),
        is_far: matches!(entry.source, Source::Git { .. }),
        refused,
    }))
}

/// The name of the marketplace with the id `id`. Blocks.
fn name_of(inner: &Inner, id: &str) -> Result<Option<String>, String> {
    let rows = inner.settings.db.call_blocking(|c| marketplaces::rows(c))?;
    let row = rows.into_iter().find(|row| row.id == id);
    Ok(row.map(|row| row.name))
}

/// The agent with the id `id` among `asked`, with the user's own copy that is to be moved there;
/// or why there is none.
fn movable<'a>(
    asked: &'a [Asked],
    id: &str,
    target: &Target,
) -> Result<(&'a Asked, OwnCopy<'a>), AgentFailure> {
    let Some(agent) = asked.iter().find(|agent| agent.view.id == id) else {
        return Err(AgentFailure {
            agent: id.to_string(),
            name: id.to_string(),
            message: NO_AGENT.to_string(),
        });
    };
    let why = match own_copy(agent, target) {
        _ if agent.driver.is_none() => agent.view.reason.clone().unwrap_or_default(),
        _ if agent.view.error.is_some() => agent.view.error.clone().unwrap_or_default(),
        None => NOT_THERE.to_string(),
        Some(own) => match own.blocked {
            None => return Ok((agent, own)),
            Some(Blocked::OtherHub) => OTHER_HUB.to_string(),
            Some(Blocked::OtherSource) => match &own.found.marketplace {
                Some(from) => mask(&format!("Installed from {from}.")),
                // By its name alone it is another plugin.
                None => mask(&format!("Installed as {}.", own.found.name)),
            },
            Some(Blocked::CantUse) => errors::agent_cant_use_plugin().message,
        },
    };
    Err(failure(agent, why))
}

/// What is left to do once everything is written down.
#[derive(Default)]
struct Begun {
    /// The ids of the agents to move it in.
    agents: Vec<String>,
    /// The ids of those that get it too, once it was moved in one.
    others: Vec<String>,
    /// The agents that are left out.
    failures: Vec<AgentFailure>,
    /// Whether this job put the plugin in the store.
    is_new: bool,
}

/// The job that moves `plugin` of the marketplace with the id `marketplace` in the agents with
/// the ids `wanted`. Only getting it into the store has the time limit of a job: each agent has
/// one of its own.
pub(super) async fn move_to_hub(
    run: &Run,
    marketplace: &str,
    plugin: &str,
    wanted: &[String],
) -> Result<(), Failure> {
    let inner = &run.inner;
    let begun: Arc<Mutex<Begun>> = Arc::default();
    let beginning = begin(run, marketplace, plugin, wanted, &begun);
    in_time(inner, &run.work, &run.changed, beginning).await?;
    let Begun {
        agents,
        others,
        mut failures,
        is_new,
    } = std::mem::take(&mut *begun.lock().unwrap_or_else(|p| p.into_inner()));
    rebuild_index(inner).await?;
    let failed = settle_each(inner, &agents, plugin).await;
    let is_none_moved = failed.len() == agents.len();
    failures.extend(failed);
    if is_new && is_none_moved {
        take_out_again(inner, plugin, others).await;
    } else {
        failures.extend(settle_each(inner, &others, plugin).await);
    }
    Failure::in_agents(failures)
}

/// Prepares the plugin when the store does not have it, and writes everything down.
async fn begin(
    run: &Run,
    marketplace: &str,
    plugin: &str,
    wanted: &[String],
    begun: &Arc<Mutex<Begun>>,
) -> Result<(), Failure> {
    let (begun, changed, id) = (begun.clone(), run.changed.clone(), marketplace.to_string());
    let (name, wanted) = (plugin.to_string(), wanted.to_vec());
    put_down(run, marketplace, plugin, move |inner, asked, ready| {
        let to_move = ToMove {
            marketplace: &id,
            plugin: &name,
            wanted: &wanted,
            asked,
        };
        write_down(inner, &to_move, ready, &begun, &changed)
    })
    .await
}

/// Prepares the plugin when the store does not have it, asks every agent, and calls `write_down`
/// with that and the shelf held for writing, on a blocking thread; again from the beginning as long
/// as it says `false`.
pub(super) async fn put_down<F>(
    run: &Run,
    marketplace: &str,
    plugin: &str,
    write_down: F,
) -> Result<(), Failure>
where
    F: Fn(&Inner, &[Asked], Option<Ready>) -> Result<bool, Failure> + Clone + Send + 'static,
{
    let inner = &run.inner;
    loop {
        let ready = prepare(run, marketplace, plugin).await?;
        run.moving();
        let asked = ask_agents(inner, None).await;
        let asked = asked.map_err(|e| inner.internal(e))?;
        let shelf = inner.write_shelf().await;
        let (writer, write_down) = (inner.clone(), write_down.clone());
        let written = inner.blocking(move || {
            let _shelf = shelf;
            write_down(&writer, &asked, ready)
        });
        if written.await?? {
            return Ok(());
        }
    }
}

struct ToMove<'a> {
    marketplace: &'a str,
    plugin: &'a str,
    wanted: &'a [String],
    asked: &'a [Asked],
}

/// Packs the plugin, unless it is installed (`ready` is `None`), and writes down what each agent
/// is to become. `false` when it has to be prepared again. After an error everything is as it
/// was. Blocks, with the shelf held for writing: all of it is done, or nothing, also when the
/// job is dropped.
fn write_down(
    inner: &Inner,
    to_move: &ToMove,
    ready: Option<Ready>,
    begun: &Mutex<Begun>,
    changed: &AtomicBool,
) -> Result<bool, Failure> {
    let ready = match ready {
        Some(ready) => match as_it_is_now(inner, ready)? {
            Some(ready) => Some(ready),
            None => return Ok(false),
        },
        None => None,
    };
    let (name, from, mcp) = match &ready {
        Some(ready) => {
            let (name, from) = (ready.entry.name.clone(), ready.row.name.clone());
            (name, from, ready.found.mcp.clone())
        }
        None => {
            let own = installed_here(inner, to_move.marketplace, to_move.plugin)?;
            let from = name_of(inner, to_move.marketplace).map_err(|e| inner.internal(e))?;
            let from = from.ok_or_else(|| not_offered(to_move.plugin))?;
            (own.marker.plugin, from, own.mcp)
        }
    };
    let target = Target {
        name: &name,
        from: &from,
        mcp: Some(&mcp),
    };
    let db = &inner.settings.db;
    let read = db.call_blocking(|c| Ok((pending::of_plugin(c, &name)?, settings::all(c)?)));
    let (left, set) = read.map_err(|e| inner.internal(e))?;
    let mut failures = Vec::new();
    let mut rows = Vec::new();
    for id in to_move.wanted {
        let row = movable(to_move.asked, id, &target).and_then(|(agent, own)| {
            let row = to_write(agent, &own, &name, &set);
            let is_going_on = |row: &Pending| row.agent == *id && row.own.is_some();
            // The backup of a move that goes on is still needed.
            if row.own.as_deref() == Some("") && !left.iter().any(is_going_on) {
                let backup = inner.backups().of(id, &name);
                backups::forget(&backup).map_err(|why| failure(agent, why))?;
            }
            Ok(row)
        });
        match row {
            Ok(row) => rows.push(row),
            Err(failed) => failures.push(failed),
        }
    }
    if rows.is_empty() {
        return Failure::in_agents(failures).map(|()| true);
    }

    let is_new = ready.is_some();
    let others: Vec<Pending> = others(to_move.asked, &target)
        // One to move it in whose own copy is gone has failed: nobody was told it gets the Hub's.
        .filter(|agent| is_new && !to_move.wanted.contains(&agent.view.id))
        .map(|agent| Pending {
            agent: agent.view.id.clone(),
            plugin: name.clone(),
            is_on: true,
            own: None,
            had_ours: false,
            error: None,
        })
        .collect();
    let write = |c: &mut Connection| write_rows(c, &rows, &others);
    match ready {
        Some(ready) => put_in_store(inner, ready, write)?,
        None => db.call_blocking(write).map_err(|e| inner.internal(e))?,
    }
    *begun.lock().unwrap_or_else(|p| p.into_inner()) = Begun {
        agents: rows.into_iter().map(|row| row.agent).collect(),
        others: others.into_iter().map(|row| row.agent).collect(),
        failures,
        is_new,
    };
    changed.store(true, Ordering::SeqCst);
    Ok(true)
}

/// Packs a plugin the store does not have, and has `write` write down what the agents are to
/// become. After an error the store does not have it. Blocks, with the shelf held for writing.
pub(super) fn put_in_store(
    inner: &Inner,
    ready: Ready,
    write: impl FnOnce(&mut Connection) -> rusqlite::Result<()>,
) -> Result<(), Failure> {
    let name = ready.entry.name.clone();
    let db = &inner.settings.db;
    // What an earlier plugin of this name left: every agent and project starts anew.
    let forgotten = db.call_blocking(|c| {
        let tx = c.transaction()?;
        projects::forget(&tx, &name)?;
        settings::forget(&tx, &name)?;
        auto::forget(&tx, &name)?;
        tx.commit()
    });
    forgotten.map_err(|e| inner.internal(e))?;
    pack_with_folders(inner, ready).map_err(|why| because(&why))?;
    db.call_blocking(write).map_err(|e| {
        if let Err(e) = take_out(inner, &name) {
            inner.internal(e);
        }
        inner.internal(e)
    })
}

fn write_rows(c: &mut Connection, rows: &[Pending], others: &[Pending]) -> rusqlite::Result<()> {
    let tx = c.transaction()?;
    for row in rows {
        pending::add_move(&tx, row)?;
    }
    for row in others {
        pending::add_new(&tx, row)?;
    }
    tx.commit()
}

/// What `agent` is to become, with the Hub's plugin `name` in the place of `own`. Where the agent
/// has the Hub's too, that goes by what is set for it.
fn to_write(agent: &Asked, own: &OwnCopy, name: &str, set: &[Setting]) -> Pending {
    let driver = agent.driver.as_ref();
    let is_by_name = driver.is_some_and(|driver| driver.get().one_per_name());
    let from = own.found.marketplace.clone().filter(|_| !is_by_name);
    let is_on = match own.ours {
        Some(ours) => settings::is_on(set, &agent.view.id, name).unwrap_or(ours.enabled),
        None => own.found.enabled,
    };
    Pending {
        agent: agent.view.id.clone(),
        plugin: name.to_string(),
        is_on,
        own: Some(from.unwrap_or_default()),
        had_ours: own.ours.is_some(),
        error: None,
    }
}

/// After no agent took the plugin this job installed: it is not installed again, unless there is
/// still something to do for it. The `others` do not get it either.
async fn take_out_again(inner: &Arc<Inner>, plugin: &str, others: Vec<String>) {
    let shelf = inner.write_shelf().await;
    let (remover, name) = (inner.clone(), plugin.to_string());
    let removed = inner.blocking(move || {
        let _shelf = shelf;
        let db = &remover.settings.db;
        let left = db.call_blocking(|c| {
            for agent in &others {
                pending::forget_new(c, agent, &name)?;
            }
            pending::of_plugin(c, &name)
        })?;
        match left.is_empty() {
            true => take_out(&remover, &name),
            false => Ok(()),
        }
    });
    if let Ok(Err(e)) = removed.await {
        inner.internal(e);
    }
}
