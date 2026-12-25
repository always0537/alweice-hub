//! Bringing the agents to what their `plugin_pending` rows say (ADR-55-4). Whatever cut an
//! earlier try off, the next one looks at the agent as it is now and does what is still missing;
//! a row goes once the agent is so. Nothing is repaired anywhere else.

use std::sync::Arc;

use hub_agent::plugins::{Found, Marker};
use hub_agent::quota::mask;
use hub_agent::registry;

use super::agents::{Change, ask_agents, change};
use super::list::in_store;
use super::package;
use super::pending::{self, Pending};
use super::service::{AgentFailure, Driver, Inner, TOO_LONG};

/// Whether the agent keeps a copy of the Hub's plugin, `own`, that is not the one `packed` in the
/// store.
pub(super) fn is_old(driver: &Driver, own: &Found, packed: &Marker) -> bool {
    driver.get().keeps_copy() && own.packed.as_ref() != Some(packed)
}

/// [`settle`] for each of the agents with the ids `agents`, and once more at the end for those
/// it failed in: how it failed then.
pub(super) async fn settle_each(
    inner: &Arc<Inner>,
    agents: &[String],
    plugin: &str,
) -> Vec<AgentFailure> {
    let mut again = Vec::new();
    for agent in agents {
        if settle(inner, agent, plugin).await.is_err() {
            again.push(agent);
        }
    }
    let mut failures = Vec::new();
    for agent in again {
        failures.extend(settle(inner, agent, plugin).await.err());
    }
    failures
}

/// Brings `plugin` in the agent with the id `agent` to what its row says, within
/// [`super::service::Settings::settle_limit`]. The row stays, with the reason, when it fails;
/// nothing is done without one. The store's index has to be right. Poll this on a Tokio worker.
pub(super) async fn settle(
    inner: &Arc<Inner>,
    agent: &str,
    plugin: &str,
) -> Result<(), AgentFailure> {
    let db = &inner.settings.db;
    let (id, name) = (agent.to_string(), plugin.to_string());
    let read = db.call(move |c| Ok((pending::find(c, &id, &name)?, registry::records(c))));
    let failure = |name: String, message: String| AgentFailure {
        agent: agent.to_string(),
        name,
        message,
    };
    let internal = |e: String| inner.internal(e).message;
    let (row, records) = match read.await {
        Ok(read) => read,
        Err(e) => return Err(failure(agent.to_string(), internal(e))),
    };
    let Some(row) = row else {
        return Ok(());
    };
    let mut records = records.unwrap_or_default().into_iter();
    let name = records.find(|record| record.id == agent);
    let name = name.map(|record| record.name).unwrap_or_default();

    let done = tokio::time::timeout(inner.settings.settle_limit, bring(inner, &row)).await;
    let done = done.unwrap_or_else(|_| Err(TOO_LONG.to_string()));
    let kept = {
        let done = done.clone();
        db.call(move |c| match done {
            Ok(()) => pending::done(c, &row.agent, &row.plugin),
            Err(why) => pending::set_error(c, &row.agent, &row.plugin, &why),
        })
    };
    let kept = kept.await.map_err(internal);
    done.and(kept).map_err(|why| failure(name, why))
}

/// Why the agent is not as `row` says.
async fn bring(inner: &Arc<Inner>, row: &Pending) -> Result<(), String> {
    let internal = |e: String| inner.internal(e).message;
    let asked = ask_agents(inner, Some(&row.agent)).await;
    let Some(agent) = asked.map_err(internal)?.pop() else {
        return Ok(());
    };
    if let Some(why) = agent.view.error {
        return Err(why);
    }
    let Some(driver) = &agent.driver else {
        return Err(agent.view.reason.unwrap_or_default());
    };
    let shelf = inner.read_shelf().await;
    let (store, name) = (inner.store(), row.plugin.clone());
    let there = inner.blocking(move || {
        let _shelf = shelf;
        in_store(&package::installed(&store), &name).cloned()
    });
    let Some(there) = there.await.map_err(|e| e.message)? else {
        return Ok(());
    };
    let name = &there.marker.plugin;

    // Before the agent's own copy: a project can have the plugin on without one.
    if driver.get().uses_folders() {
        make_folder(inner, driver.clone(), name.clone()).await?;
    }
    let Some(own) = agent.plugin(name, true) else {
        return Ok(());
    };
    if is_old(driver, own, &there.marker) {
        change(inner, &agent, name, Change::Copy).await?;
    }
    // The store can have got one that this agent cannot use while it was not there to be asked.
    let on = row.is_on && driver.get().usable(&there.mcp);
    change(inner, &agent, name, Change::Set(on)).await
}

/// Makes the folder that turns the plugin on for a project from what the store holds now, unless
/// it is.
async fn make_folder(inner: &Arc<Inner>, driver: Driver, name: String) -> Result<(), String> {
    let shelf = inner.write_shelf().await;
    let folders = inner.switch_folders();
    let made = inner.blocking(move || {
        let _shelf = shelf;
        match folders.is_current(&name) {
            true => Ok(()),
            false => folders.make_on(&name, driver.get()),
        }
    });
    made.await.map_err(|e| e.message)?.map_err(|why| mask(&why))
}
