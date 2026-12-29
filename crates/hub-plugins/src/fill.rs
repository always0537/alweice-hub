//! Bringing every agent to what is set for it (ADR-64-1): one whose user changed a plugin of the
//! Hub's there gets it back as it is set, one that lacks a plugin the store holds gets it (PRD-63),
//! turned off when nothing is set, and one that holds an old copy gets the store's. A plugin that is
//! being removed ([`super::removals`]) is left alone.
//!
//! It is looked for when the core starts, when a page asks, when an agent is registered, when one
//! is asked for its own plugins ([`super::outside`]) and once a minute. Looking runs the agents' CLIs, so it is done beside the jobs. What it finds only says
//! whether a job is needed: the job looks again.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use hub_agent_base::plugins::Stamp;
use tokio::time::{Instant, MissedTickBehavior, interval_at};

use super::agents::{Asked, agents, ask, ask_agents, has_agents, stamps};
use super::auto;
use super::checks;
use super::installed::rebuild_index;
use super::list::in_store;
use super::package::{self, Installed};
use super::pending::{self, Pending};
use super::removals;
use super::service::{AgentFailure, Failure, Held, Inner, Plugins, Task};
use super::settings::{self, Setting};
use super::settle::{is_old, settle};

/// Which agents a look asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Look {
    All,
    /// Those whose plugins may have changed since they were last asked.
    Changed,
}

#[derive(Default)]
pub(super) struct State {
    is_looking: bool,
    /// All were asked for while it looked: what it had seen by then can be old.
    again: bool,
    /// Something was not as it is set while the job ran, which may not have seen it.
    pub after_job: bool,
    seen: Seen,
}

/// What the agents that answered were like right before they were asked, by their ids.
#[derive(Default)]
struct Seen {
    stamps: HashMap<String, Stamp>,
    /// How many jobs have ended.
    jobs: u64,
}

impl State {
    /// A job ended: the store or what is set can be another now, which no stamp shows.
    pub fn job_ended(&mut self) {
        self.seen.stamps.clear();
        self.seen.jobs += 1;
    }
}

/// A plugin that is not in an agent as it is set.
struct Unlike {
    /// The agent's id.
    agent: String,
    plugin: String,
}

impl Plugins {
    /// Looks for agents that are not as is set, and has a job change them. Does not wait for it.
    pub fn fill(&self) {
        start(&self.0, &mut self.0.lock(), Look::All);
    }
}

pub(super) fn start(inner: &Arc<Inner>, held: &mut Held, look_at: Look) {
    if held.stopping {
        return;
    }
    if held.fill.is_looking {
        // The next minute looks again by itself.
        held.fill.again |= look_at == Look::All;
        return;
    }
    held.fill.is_looking = true;
    while held.tasks.try_join_next().is_some() {}
    held.tasks.spawn(look(inner.clone(), look_at));
}

/// Looks every `every` until the core stops, also for marketplaces to check and plugins to update.
pub(super) fn keep_looking(inner: &Arc<Inner>, every: Duration) {
    // Weak: the task is in what it would keep alive.
    let weak = Arc::downgrade(inner);
    inner.lock().tasks.spawn(async move {
        let mut ticks = interval_at(Instant::now() + every, every);
        ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            ticks.tick().await;
            let Some(inner) = weak.upgrade() else {
                return;
            };
            start(&inner, &mut inner.lock(), Look::Changed);
            inner.project_sync.wake();
            checks::look_for_due(&inner).await;
            auto::look_again(&inner);
        }
    });
}

/// Lets the next look start, also after a panic.
struct Looking(Arc<Inner>);

impl Drop for Looking {
    fn drop(&mut self) {
        let mut held = self.0.lock();
        held.fill.is_looking = false;
        if std::mem::take(&mut held.fill.again) {
            start(&self.0, &mut held, Look::All);
        }
    }
}

async fn look(inner: Arc<Inner>, look_at: Look) {
    let _looking = Looking(inner.clone());
    match unlike(&inner, look_at).await {
        Ok(unlike) => have_changed(&inner, &unlike),
        Err(e) => {
            inner.internal(e);
        }
    }
}

/// Has a job change what is `unlike` what is set, when there is any.
fn have_changed(inner: &Arc<Inner>, unlike: &[Unlike]) {
    if !unlike.is_empty() {
        // Refused only when the core stops.
        let _ = Plugins(inner.clone()).enqueue(Task::Fill(Vec::new()));
    }
}

/// A look at agents that were `asked` for something else. `left` is what was still to be done
/// before that.
pub(super) async fn see_to(
    inner: &Arc<Inner>,
    asked: &[Asked],
    installed: &[Installed],
    left: &[Pending],
) -> Result<(), String> {
    let unlike = compare(inner, asked, installed, left).await?;
    have_changed(inner, &unlike);
    Ok(())
}

/// What is not as it is set in the agents, but for what is written down for them already: one that
/// failed is not for this to try again. Its user can, the next start does, and where the plugin
/// updates itself, so does the look of every hour ([`super::auto`]), also while a newer one does not
/// get into the store.
async fn unlike(inner: &Arc<Inner>, look_at: Look) -> Result<Vec<Unlike>, String> {
    // Before anything is read: what a job changes meanwhile is not in the stamps.
    let jobs = inner.lock().fill.seen.jobs;
    let installed = installed(inner).await?;
    if installed.is_empty() || !has_agents(inner).await? {
        return Ok(Vec::new());
    }
    // Before they are asked: a job that ends in between has deleted its rows by then, and what the
    // agent said is from before.
    let left = inner.settings.db.call(|c| pending::all(c)).await?;
    let mut asked = agents(inner, None).await?;
    let mut stamps = stamps(inner, &asked).await?;
    if look_at == Look::Changed {
        let held = inner.lock();
        let seen = &held.fill.seen.stamps;
        asked.retain(|agent| {
            let stamp = stamps.get(&agent.view.id);
            stamp.is_none() || stamp != seen.get(&agent.view.id)
        });
    }
    ask(inner, &mut asked).await?;
    let unlike = compare(inner, &asked, &installed, &left).await?;

    let answered = |id: &String| {
        let mut asked = asked.iter();
        asked.any(|agent| agent.view.id == *id && agent.view.error.is_none())
    };
    stamps.retain(|id, _| answered(id));
    let seen = &mut inner.lock().fill.seen;
    if seen.jobs == jobs {
        seen.stamps.extend(stamps);
    }
    Ok(unlike)
}

/// Writes down how `asked` have the plugins where nobody knows it yet, and tells what is not as it
/// is set. `left` is what was still to be done before they were asked.
async fn compare(
    inner: &Arc<Inner>,
    asked: &[Asked],
    installed: &[Installed],
    left: &[Pending],
) -> Result<Vec<Unlike>, String> {
    let installed = &but_removed(inner, installed).await?;
    settings::keep(inner, asked, installed, left).await?;
    let set = inner.settings.db.call(|c| settings::all(c)).await?;
    let mut unlike = Vec::new();
    for agent in asked {
        for there in installed {
            if to_become(agent, there, left, &set).is_some() {
                unlike.push(Unlike {
                    agent: agent.view.id.clone(),
                    plugin: there.marker.plugin.clone(),
                });
            }
        }
    }
    Ok(unlike)
}

async fn installed(inner: &Arc<Inner>) -> Result<Vec<Installed>, String> {
    let shelf = inner.read_shelf().await;
    let store = inner.store();
    let read = tokio::task::spawn_blocking(move || {
        let _shelf = shelf;
        package::installed(&store)
    });
    read.await.map_err(|e| e.to_string())
}

/// Those of `installed` that are not being removed.
async fn but_removed(inner: &Inner, installed: &[Installed]) -> Result<Vec<Installed>, String> {
    let installed = installed.to_vec();
    let read = inner.settings.db.call(move |c| {
        let mut left = Vec::new();
        for there in installed {
            if !removals::is_marked(c, &there.marker.plugin)? {
                left.push(there);
            }
        }
        Ok(left)
    });
    read.await
}

/// Whether the plugin is to be on in the agent; `None` when it is there as it is set, or is to be
/// left alone.
fn to_become(agent: &Asked, there: &Installed, left: &[Pending], set: &[Setting]) -> Option<bool> {
    let name = &there.marker.plugin;
    let driver = agent.driver.as_ref()?;
    let is_written = |row: &Pending| row.agent == agent.view.id && row.plugin == *name;
    if agent.view.error.is_some() || left.iter().any(is_written) {
        return None;
    }
    let set = settings::is_on(set, &agent.view.id, name);
    let Some(own) = agent.plugin(name, true) else {
        // In an agent that goes by name alone, off is not installed.
        let is_wanted = set == Some(true) || !driver.get().one_per_name();
        let is_lacking = is_wanted && agent.can_take(name, Some(&there.mcp));
        return is_lacking.then_some(set == Some(true));
    };
    let on = match set {
        Some(on) => on && driver.get().usable(&there.mcp),
        None => own.enabled,
    };
    (own.enabled != on || is_old(driver, own, &there.marker)).then_some(on)
}

/// The job that brings the agents to what is set, one plugin in one agent at a time, each with a time
/// limit of its own. Between two of them it lets the jobs go first that wait by then. `failures`
/// are those from before it did.
pub(super) async fn fill(
    inner: &Arc<Inner>,
    mut failures: Vec<AgentFailure>,
) -> Result<(), Failure> {
    rebuild_index(inner).await?;
    let unlike = unlike(inner, Look::All)
        .await
        .map_err(|e| inner.internal(e))?;
    let mut has_filled = false;
    for Unlike { agent, plugin } in unlike {
        if has_filled && inner.lock().fill_later(&failures) {
            return Ok(());
        }
        let limit = inner.settings.settle_limit;
        let written = tokio::time::timeout(limit, write_down(inner, &agent, &plugin)).await;
        // One that does not answer any more is as one that cannot be read: not now.
        match written {
            Ok(Ok(true)) => {}
            Ok(Ok(false)) | Err(_) => continue,
            Ok(Err(e)) => return Err(inner.internal(e)),
        }
        has_filled = true;
        if let Err(failed) = settle(inner, &agent, &plugin).await
            // Each row has its own reason.
            && !failures.iter().any(|there| there.agent == failed.agent)
        {
            failures.push(failed);
        }
    }
    Failure::in_agents(failures)
}

/// Writes down what `plugin` is to become in the agent; `false` when it is as it is set by now, or
/// is being removed. Before the agent is changed: Claude Code turns on what it installs, and after a
/// stop only the row says that it is to be off.
async fn write_down(inner: &Arc<Inner>, agent: &str, plugin: &str) -> Result<bool, String> {
    let installed = installed(inner).await?;
    let db = &inner.settings.db;
    let read = db.call(|c| Ok((pending::all(c)?, settings::all(c)?)));
    let (left, set) = read.await?;
    let asked = ask_agents(inner, Some(agent)).await?.pop();
    let (Some(there), Some(asked)) = (in_store(&installed, plugin), asked) else {
        return Ok(false);
    };
    let Some(is_on) = to_become(&asked, there, &left, &set) else {
        return Ok(false);
    };
    let row = Pending {
        agent: agent.to_string(),
        plugin: plugin.to_string(),
        is_on,
        own: None,
        had_ours: false,
        error: None,
    };
    let written = db.call(move |c| {
        let tx = c.transaction()?;
        if removals::is_marked(&tx, &row.plugin)? {
            return Ok(false);
        }
        pending::add(&tx, &row)?;
        tx.commit()?;
        Ok(true)
    });
    written.await
}

#[cfg(test)]
mod tests;
