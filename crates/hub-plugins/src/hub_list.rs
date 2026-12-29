//! `GET /api/plugins/hub`: what the Hub itself knows of its plugins. Only its database and its
//! folders are read, so it is there at once, whatever the agents do.

use serde::Serialize;
use serde_json::Value;

use super::agents::{Asked, agents};
use super::auto;
use super::folder::same_name;
use super::list::{MarketplaceView, Offered, Shown, is_in_hand, read_folders, show};
use super::package::Installed;
use super::pending::{self, Pending};
use super::removals::{self, Removal};
use super::service::{Plugins, Progress, Task};
use super::settings::{self, Setting};

/// The body.
#[derive(Serialize)]
pub(crate) struct HubList {
    git: bool,
    agents: Vec<AgentView>,
    marketplaces: Vec<MarketplaceView>,
    plugins: Vec<PluginView>,
    #[serde(flatten)]
    progress: Progress,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AgentView {
    id: String,
    name: String,
    kind: String,
    kind_name: String,
    available: bool,
    reason: Option<String>,
}

#[derive(Serialize)]
struct PluginView {
    #[serde(flatten)]
    plugin: Shown,
    /// Whether it updates itself; `None` when it is not installed.
    #[serde(rename = "autoUpdate")]
    auto_update: Option<bool>,
    /// Why it could not be replaced the last time that was tried unasked.
    #[serde(rename = "autoError")]
    auto_error: Option<Value>,
    agents: Vec<StateView>,
    /// Set when it is being removed.
    removing: Option<RemovingView>,
}

#[derive(Serialize)]
struct RemovingView {
    /// `None` when a job is about to remove it, or it was not tried yet.
    error: Option<String>,
}

#[derive(Serialize)]
struct StateView {
    /// The agent's.
    id: String,
    state: State,
    /// Set when something is still to be done there and no job is about to do it.
    pending: Option<PendingView>,
}

/// How a plugin is to be in an agent, the first that holds.
#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum State {
    Unavailable,
    /// The agent would not load one of its MCP servers.
    CantUse,
    On,
    Off,
    /// Nothing is set, or it is not installed.
    Unknown,
}

#[derive(Serialize)]
struct PendingView {
    /// `None` when it was not tried yet.
    error: Option<String>,
}

/// What the rows of the plugins are made from.
struct Known {
    agents: Vec<Asked>,
    installed: Vec<Installed>,
    /// The jobs that are not finished.
    tasks: Vec<Task>,
    left: Vec<Pending>,
    set: Vec<Setting>,
    removals: Vec<Removal>,
    /// The names of the plugins that do not update themselves.
    auto_off: Vec<String>,
    /// See [`auto::errors`].
    auto_errors: Vec<(String, Value)>,
}

impl Plugins {
    pub(crate) async fn hub_list(&self) -> Result<HubList, String> {
        let inner = &self.0;
        let (agents, folders) = tokio::join!(agents(inner, None), read_folders(inner));
        let (agents, mut folders) = (agents?, folders?);
        let rows = folders.rows();
        // Before the rows are read: a job that ends in between has deleted its rows by then.
        let tasks = inner.lock().unfinished_tasks();
        // Together: a row that goes becomes what is set.
        let read = inner.settings.db.call(|c| {
            let tx = c.transaction()?;
            let left = pending::all(&tx)?;
            let (set, removals) = (settings::all(&tx)?, removals::all(&tx)?);
            let (auto_off, auto_errors) = (auto::all_off(&tx)?, auto::errors(&tx)?);
            Ok((left, set, removals, auto_off, auto_errors))
        });
        let (left, set, removals, auto_off, auto_errors) = read.await?;
        let known = Known {
            agents,
            installed: folders.installed,
            tasks,
            left,
            set,
            removals,
            auto_off,
            auto_errors,
        };
        Ok(HubList {
            git: inner.settings.git.is_some(),
            marketplaces: folders.marketplaces,
            plugins: rows.iter().map(|row| view(row, &known)).collect(),
            agents: known.agents.into_iter().map(agent_view).collect(),
            progress: self.progress(),
        })
    }
}

fn agent_view(agent: Asked) -> AgentView {
    AgentView {
        kind: agent.kind().to_string(),
        kind_name: agent.kind_name,
        id: agent.view.id,
        name: agent.view.name,
        available: agent.view.available,
        reason: agent.view.reason,
    }
}

fn view(offered: &Offered, known: &Known) -> PluginView {
    let own = offered.installed(&known.installed);
    let states = known.agents.iter().map(|agent| {
        let id = &agent.view.id;
        let left = own.and_then(|own| {
            let name = &own.marker.plugin;
            let mut left = known.left.iter();
            left.find(|row| row.agent == *id && same_name(&row.plugin, name))
        });
        let undone = left.filter(|row| !is_in_hand(&known.tasks, row));
        StateView {
            id: id.clone(),
            state: state(agent, offered, own, left, &known.set),
            pending: undone.map(|row| PendingView {
                error: row.error.clone(),
            }),
        }
    });
    PluginView {
        auto_update: own.map(|own| auto::is_on(&known.auto_off, &own.marker.plugin)),
        auto_error: own.and_then(|own| {
            let mut errors = known.auto_errors.iter();
            let of_it = errors.find(|(name, _)| same_name(name, &own.marker.plugin));
            of_it.map(|(_, error)| error.clone())
        }),
        agents: states.collect(),
        removing: own.and_then(|own| removing(&own.marker.plugin, known)),
        plugin: show(offered, own, &known.installed),
    }
}

fn removing(name: &str, known: &Known) -> Option<RemovingView> {
    let mut removals = known.removals.iter();
    let removal = removals.find(|removal| same_name(&removal.plugin, name))?;
    let is_in_hand = known.tasks.iter().any(|task| task.removes(name));
    Some(RemovingView {
        error: removal.error.clone().filter(|_| !is_in_hand),
    })
}

/// `own` is what the store has of the plugin, and `left` what is still to be done with it.
fn state(
    agent: &Asked,
    offered: &Offered,
    own: Option<&Installed>,
    left: Option<&Pending>,
    set: &[Setting],
) -> State {
    let Some(driver) = &agent.driver else {
        return State::Unavailable;
    };
    let mcp = offered.mcp(own);
    if mcp.is_some_and(|mcp| !driver.get().usable(mcp)) {
        return State::CantUse;
    }
    let is_on = own.and_then(|own| {
        let is_to_be_on = left.map(|row| row.is_on);
        is_to_be_on.or_else(|| settings::is_on(set, &agent.view.id, &own.marker.plugin))
    });
    match is_on {
        Some(true) => State::On,
        Some(false) => State::Off,
        None => State::Unknown,
    }
}
