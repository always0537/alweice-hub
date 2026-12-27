//! Giving every agent the plugins the store holds (PRD-63): an agent registered after a plugin
//! was installed, or one that could not be used at the time, gets it, turned off.
//!
//! Looking which are missing runs the agents' CLIs, so it is done beside the jobs. What it finds
//! only says whether a job is needed: the job looks again.

use std::sync::Arc;

use super::agents::{Asked, ask_agents, has_agents};
use super::installed::rebuild_index;
use super::list::in_store;
use super::package::{self, Installed};
use super::pending::{self, Pending};
use super::service::{AgentFailure, Failure, Held, Inner, Plugins, Task};
use super::settings;
use super::settle::settle;

#[derive(Default)]
pub(super) struct State {
    is_looking: bool,
    /// Asked for while it looked: what it had seen by then can be old.
    again: bool,
    /// Something was missing while the job ran, which may not have seen it.
    pub after_job: bool,
}

/// A plugin an agent does not have.
struct Missing {
    /// The agent's id.
    agent: String,
    plugin: String,
}

impl Plugins {
    /// Looks for agents that lack a plugin, and has a job install them. Does not wait for it.
    pub(crate) fn fill(&self) {
        start(&self.0, &mut self.0.lock());
    }
}

pub(super) fn start(inner: &Arc<Inner>, held: &mut Held) {
    if held.stopping {
        return;
    }
    if held.fill.is_looking {
        held.fill.again = true;
        return;
    }
    held.fill.is_looking = true;
    while held.tasks.try_join_next().is_some() {}
    held.tasks.spawn(look(inner.clone()));
}

/// Lets the next look start, also after a panic.
struct Looking(Arc<Inner>);

impl Drop for Looking {
    fn drop(&mut self) {
        let mut held = self.0.lock();
        held.fill.is_looking = false;
        if std::mem::take(&mut held.fill.again) {
            start(&self.0, &mut held);
        }
    }
}

async fn look(inner: Arc<Inner>) {
    let _looking = Looking(inner.clone());
    match missing(&inner).await {
        Ok(missing) if missing.is_empty() => {}
        Ok(_) => {
            // Refused only when the core stops.
            let _ = Plugins(inner).enqueue(Task::Fill(Vec::new()));
        }
        Err(e) => {
            inner.internal(e);
        }
    }
}

/// What each agent lacks, but for what is written down for it already: one that failed waits for
/// its user to try again, or for the next start.
async fn missing(inner: &Arc<Inner>) -> Result<Vec<Missing>, String> {
    let installed = installed(inner).await?;
    if installed.is_empty() || !has_agents(inner).await? {
        return Ok(Vec::new());
    }
    // Before they are asked: a job that ends in between has deleted its rows by then, and what the
    // agent said is from before.
    let left = inner.settings.db.call(|c| pending::all(c)).await?;
    let asked = ask_agents(inner, None).await?;
    settings::keep(inner, &asked, &installed, &left).await?;
    let mut missing = Vec::new();
    for agent in &asked {
        for there in &installed {
            if lacks(agent, there, &left) {
                missing.push(Missing {
                    agent: agent.view.id.clone(),
                    plugin: there.marker.plugin.clone(),
                });
            }
        }
    }
    Ok(missing)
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

fn lacks(agent: &Asked, there: &Installed, left: &[Pending]) -> bool {
    let name = &there.marker.plugin;
    let is_written = |row: &Pending| row.agent == agent.view.id && row.plugin == *name;
    let driver = agent.driver.as_ref();
    // In an agent that goes by name alone, off is not installed.
    driver.is_some_and(|driver| !driver.get().one_per_name())
        && agent.view.error.is_none()
        && agent.can_take(name, Some(&there.mcp))
        && agent.plugin(name, true).is_none()
        && !left.iter().any(is_written)
}

/// The job that installs what is missing, one plugin in one agent at a time, each with a time
/// limit of its own. Between two of them it lets the jobs go first that wait by then. `failures`
/// are those from before it did.
pub(super) async fn fill(
    inner: &Arc<Inner>,
    mut failures: Vec<AgentFailure>,
) -> Result<(), Failure> {
    rebuild_index(inner).await?;
    let missing = missing(inner).await.map_err(|e| inner.internal(e))?;
    let mut has_filled = false;
    for Missing { agent, plugin } in missing {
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

/// Writes down that the agent is to have `plugin`, turned off; `false` when it does not lack it
/// any more. Before it is installed: Claude Code turns on what it installs, and after a stop
/// only the row says that it is to be off.
async fn write_down(inner: &Arc<Inner>, agent: &str, plugin: &str) -> Result<bool, String> {
    let installed = installed(inner).await?;
    let asked = ask_agents(inner, Some(agent)).await?.pop();
    let left = inner.settings.db.call(|c| pending::all(c)).await?;
    let (Some(there), Some(asked)) = (in_store(&installed, plugin), asked) else {
        return Ok(false);
    };
    if !lacks(&asked, there, &left) {
        return Ok(false);
    }
    let row = Pending {
        agent: agent.to_string(),
        plugin: plugin.to_string(),
        is_on: false,
        own: None,
        had_ours: false,
        error: None,
    };
    let db = &inner.settings.db;
    db.call(move |c| pending::add(c, &row)).await?;
    Ok(true)
}

#[cfg(test)]
mod tests;
