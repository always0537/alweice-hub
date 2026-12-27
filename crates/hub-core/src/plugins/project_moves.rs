//! Moving a plugin an agent has for one project only to the Hub (PRD-64). The Hub's is installed in
//! the agent's account, turned off, and then turned on for this one project: no other project gets
//! it. A plugin that is new in the store is installed in the other agents too, turned off.
//!
//! The user has one that works at every moment: their own goes last, once the Hub's is installed and
//! the project's files say that it is on. Whatever stops a move before that, asking for it again goes
//! on with it. That is why the plugin stays in the store after a failure: agents that are not asked
//! again have it by then, and it is off.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use hub_agent::plugins::{Found, ProjectProblem};

use super::agents::{Asked, Change, change};
use super::installed::{Ready, as_it_is_now, because, failure, installed_here, rebuild_index};
use super::moves::{NO_AGENT, put_down, put_in_store};
use super::outside::{Movable, movable_copy};
use super::own_copies::{Target, others};
use super::pending::{self, Pending};
use super::project_place::Place;
use super::project_sync::Turn;
use super::projects::{ProjectPlugins, Switches};
use super::removals::{self, refuse_marked};
use super::service::{AgentFailure, Failure, Inner, Refused, Run, in_time};
use super::settings;
use super::settle::settle_each;
use crate::error::ApiError;

const SWITCHED: &str = "Your own copy was turned on or off meanwhile. Try again.";

/// What is moved.
#[derive(Clone)]
pub(super) struct From {
    /// The marketplace's id.
    pub marketplace: String,
    pub plugin: String,
    /// The agent's id.
    pub agent: String,
}

/// What is left to do in the accounts once everything is written down.
#[derive(Default)]
struct Begun {
    /// Whether the agent still has to get the Hub's.
    is_lacking: bool,
    /// The ids of the other agents that get it.
    others: Vec<String>,
}

/// Why nothing is changed in a project.
pub(super) fn why_not_written(problem: &ProjectProblem) -> &'static str {
    match problem {
        ProjectProblem::Tracked => "This project's settings file is shared in Git.",
        ProjectProblem::Link => "This project's settings folder is a link.",
        ProjectProblem::Unreadable => "This project's settings file can't be read.",
        ProjectProblem::Busy => "This project's settings file keeps changing. Try again.",
        ProjectProblem::Missing => "This project's folder is not there.",
        ProjectProblem::AccountFolder => "This project's folder holds the agent's own settings.",
        ProjectProblem::SameName | ProjectProblem::Failed(_) | ProjectProblem::Untrusted => {
            "This project's settings can't be written; see logs/core.log."
        }
    }
}

/// The job that moves what `from` names in the project with the key `project`. Only getting the
/// plugin into the store has the time limit of a job, as for [`super::moves::move_to_hub`].
pub(super) async fn move_to_hub(run: &Run, from: From, project: &str) -> Result<(), Failure> {
    let inner = &run.inner;
    let there = inner.project_plugins().zip(inner.place(project));
    let (projects, place) =
        there.ok_or_else(|| because("This project is not in the Hub any more."))?;
    let copy = match find(inner, &from, &place).await? {
        Ok(Movable { copy, .. }) => copy,
        Err(failed) => return Failure::in_agents(vec![failed]),
    };

    let begun: Arc<Mutex<Begun>> = Arc::default();
    let (moved, kept, changed) = (from.clone(), begun.clone(), run.changed.clone());
    let beginning = put_down(
        run,
        &from.marketplace,
        &from.plugin,
        move |inner, asked, ready| write_down(inner, &moved, asked, ready, &kept, &changed),
    );
    in_time(inner, &run.work, &run.changed, beginning).await?;
    let Begun { is_lacking, others } =
        std::mem::take(&mut *begun.lock().unwrap_or_else(|p| p.into_inner()));
    rebuild_index(inner).await?;
    let mut failures = Vec::new();
    if is_lacking {
        failures = settle_each(inner, std::slice::from_ref(&from.agent), &from.plugin).await;
    }
    let is_installed = failures.is_empty();
    // Whatever became of the first one: the store has it, and nobody else would install it there.
    failures.extend(settle_each(inner, &others, &from.plugin).await);
    if is_installed {
        let taken = take_place(&projects, &from, &place, copy.found.enabled).await?;
        failures.extend(taken.err());
    }
    Failure::in_agents(failures)
}

async fn find(
    inner: &Arc<Inner>,
    from: &From,
    place: &Place,
) -> Result<Result<Movable, AgentFailure>, Failure> {
    let (agent, marketplace) = (&from.agent, &from.marketplace);
    let found = movable_copy(inner, agent, place, marketplace, &from.plugin).await;
    found.map_err(|e| inner.internal(e))
}

/// Packs the plugin, unless it is installed (`ready` is `None`), and writes down which agents are to
/// get it, turned off. In the store already, it only goes to the agent it is moved in, as is set for
/// that. `false` when it has to be prepared again. Blocks, with the shelf held for writing.
fn write_down(
    inner: &Inner,
    from: &From,
    asked: &[Asked],
    ready: Option<Ready>,
    begun: &Mutex<Begun>,
    changed: &AtomicBool,
) -> Result<bool, Failure> {
    let mut agents = asked.iter();
    let agent = agents.find(|agent| agent.view.id == from.agent);
    let agent = agent.ok_or_else(|| because(NO_AGENT))?;
    let now = match ready {
        Some(ready) => match as_it_is_now(inner, ready)? {
            Some(ready) => install_new(inner, agent, asked, ready)?,
            None => return Ok(false),
        },
        None => install_known(inner, from, agent)?,
    };
    *begun.lock().unwrap_or_else(|p| p.into_inner()) = now;
    changed.store(true, Ordering::SeqCst);
    Ok(true)
}

fn new_row(agent: &str, plugin: &str, is_on: bool) -> Pending {
    Pending {
        agent: agent.to_string(),
        plugin: plugin.to_string(),
        is_on,
        own: None,
        had_ours: false,
        error: None,
    }
}

fn install_new(
    inner: &Inner,
    agent: &Asked,
    asked: &[Asked],
    ready: Ready,
) -> Result<Begun, Failure> {
    let name = ready.entry.name.clone();
    let target = Target {
        name: &name,
        from: &ready.row.name,
        mcp: Some(&ready.found.mcp),
    };
    let takers = others(asked, &target).map(|taker| taker.view.id.clone());
    let (own, others): (Vec<String>, Vec<String>) = takers.partition(|id| *id == agent.view.id);
    if own.is_empty() {
        let why = agent.view.error.clone().or(agent.view.reason.clone());
        let why = why.unwrap_or_else(|| ApiError::agent_cant_use_plugin().message);
        Failure::in_agents(vec![failure(agent, why)])?;
    }
    let rows = own
        .iter()
        .chain(&others)
        .map(|id| new_row(id, &name, false));
    let rows: Vec<Pending> = rows.collect();
    put_in_store(inner, ready, |c| {
        let tx = c.transaction()?;
        for row in &rows {
            pending::add_new(&tx, row)?;
        }
        tx.commit()
    })?;
    Ok(Begun {
        is_lacking: true,
        others,
    })
}

fn install_known(inner: &Inner, from: &From, agent: &Asked) -> Result<Begun, Failure> {
    let there = installed_here(inner, &from.marketplace, &from.plugin)?;
    let (id, name) = (&agent.view.id, &there.marker.plugin);
    let is_there = agent.plugin(name, true).is_some();
    let written = inner.settings.db.call_blocking(|c| {
        let tx = c.transaction()?;
        if removals::is_marked(&tx, name)? {
            return Ok(None);
        }
        if !is_there {
            let is_on = settings::find(&tx, id, name)?.unwrap_or(false);
            pending::add(&tx, &new_row(id, name, is_on))?;
        }
        // An earlier move can have been cut off between installing it and turning it off.
        let left = pending::find(&tx, id, name)?;
        tx.commit()?;
        Ok(Some(!is_there || left.is_some_and(|row| row.own.is_none())))
    });
    let is_lacking = written.map_err(|e| inner.internal(e))?;
    Ok(Begun {
        is_lacking: is_lacking.ok_or_else(ApiError::plugin_removing)?,
        others: Vec::new(),
    })
}

/// Turns the Hub's plugin on in the project when the user's own `was_on`, and removes that. Nobody
/// else writes to a project meanwhile: the agent's CLI changes the same file.
async fn take_place(
    projects: &ProjectPlugins,
    from: &From,
    place: &Place,
    was_on: bool,
) -> Result<Result<(), AgentFailure>, Failure> {
    let inner = &projects.inner;
    let turn = projects.turn().await;
    // Installing took a while: the user can have changed the project since.
    let Movable { agent, copy } = match find(inner, from, place).await? {
        Ok(movable) => movable,
        Err(failed) => return Ok(Err(failed)),
    };
    // Neither one that was just turned off is to come back as the Hub's, nor one that was just turned
    // on to go without the Hub's being on: the next move goes by how it is now.
    if copy.found.enabled != was_on {
        return Ok(Err(failure(&agent, SWITCHED.to_string())));
    }
    let taken = replace_own(projects, &turn, from, place, &agent, &copy.found, was_on).await;
    Ok(taken.map_err(|why| failure(&agent, why)))
}

async fn replace_own(
    projects: &ProjectPlugins,
    turn: &Turn,
    from: &From,
    place: &Place,
    agent: &Asked,
    own: &Found,
    was_on: bool,
) -> Result<(), String> {
    let inner = &projects.inner;
    let (kind, name) = (agent.kind(), &from.plugin);
    if agent.plugin(name, true).is_none() {
        return Err(format!("{name} is not installed any more."));
    }
    if was_on {
        turn_on(projects, turn, kind, place, name).await?;
    }
    // The Hub's would go right after the user's own.
    refuse_marked(inner, name)
        .await
        .map_err(|refused| match refused {
            Refused::Internal(e) => inner.internal(e).message,
            _ => ApiError::plugin_removing().message,
        })?;
    let remove = Change::RemoveFromProject {
        root: place.root(),
        from: own.marketplace.as_deref().unwrap_or_default(),
    };
    let removed = change(inner, agent, name, remove).await;
    // Also after a failure: the CLI may have written the file all the same.
    let written = write(projects, turn, kind, place).await;
    removed?;
    match was_on {
        true => written.map(|_| ()),
        // Whatever is wrong with the files is about other plugins.
        false => Ok(()),
    }
}

/// Turns the Hub's plugin on in the project; after an error what is set is as it was.
async fn turn_on(
    projects: &ProjectPlugins,
    turn: &Turn,
    kind: &str,
    place: &Place,
    name: &str,
) -> Result<(), String> {
    let internal = |e: String| projects.inner.internal(e).message;
    let before = projects.replace(kind, place.key(), name, Some(true)).await;
    let before = before.map_err(internal)?;
    let written = write(projects, turn, kind, place).await;
    let written = written.and_then(|switches| match switches.get(name) {
        Some(true) => Ok(()),
        // Nothing is written of one that is being removed.
        _ => Err(ApiError::plugin_removing().message),
    });
    if written.is_err()
        && let Err(e) = projects.replace(kind, place.key(), name, before).await
    {
        internal(e);
    }
    written
}

/// Brings the project's files to what is set, which it answers; an error when they do not say so.
async fn write(
    projects: &ProjectPlugins,
    turn: &Turn,
    kind: &str,
    place: &Place,
) -> Result<Switches, String> {
    let written = projects.write_in_turn(turn, kind, place).await;
    let written = written.map_err(|e| projects.inner.internal(e).message)?;
    match &written.problem {
        Some(problem) => Err(why_not_written(problem).to_string()),
        None => Ok(written.switches),
    }
}
