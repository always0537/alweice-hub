//! `GET /api/plugins`: every plugin the marketplaces offer and the store holds, and what each
//! agent says of it.
//!
//! What is installed is what the store holds; whether it is on is asked from every agent each
//! time (ADR-53-3), all of them at once. An agent or a marketplace that cannot be read says so
//! itself and does not stop the others.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hub_agent::plugins::{Found as InAgent, Hub};
use hub_agent::quota::mask;
use hub_agent::registry::{self, Record};
use hub_agent::session::AgentCtx;
use hub_agent::{AgentEnv, Status, adapters};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use time::OffsetDateTime;
use time::macros::format_description;
use tokio::task::JoinSet;

use super::folder::same_name;
use super::inspect::{self, inspect};
use super::market::{Entry, Source, read_marketplace};
use super::marketplaces::{self, Row, why_not_read};
use super::package::{self, Installed};
use super::service::{Driver, Inner, Plugins};

/// What was found in the plugins of a marketplace at one commit, by the plugin's name.
#[derive(Default)]
pub(super) struct Inspected {
    commit: String,
    found: HashMap<String, Arc<inspect::Found>>,
}

/// The body of `GET /api/plugins`.
#[derive(Serialize)]
pub(crate) struct List {
    git: bool,
    agents: Vec<AgentView>,
    marketplaces: Vec<MarketplaceView>,
    plugins: Vec<PluginView>,
    outside: Vec<OutsideView>,
    jobs: Vec<Value>,
}

#[derive(Serialize)]
struct AgentView {
    id: String,
    name: String,
    available: bool,
    /// What Agent settings says; `None` when available.
    reason: Option<String>,
    /// Why its plugins could not be read.
    error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MarketplaceView {
    id: String,
    name: String,
    url: String,
    refreshed_at: String,
    error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PluginView {
    marketplace: String,
    name: String,
    description: Option<String>,
    version: Option<String>,
    /// This and the two below are `None` when nobody has looked into the plugin.
    skills: Option<usize>,
    mcp_servers: Option<usize>,
    claude_only_text: Option<bool>,
    install: Install,
    extras: Vec<String>,
    installed: bool,
    agents: Vec<StateView>,
}

#[derive(Serialize)]
struct StateView {
    id: String,
    state: State,
}

#[derive(Serialize)]
struct OutsideView {
    agent: String,
    name: String,
    marketplace: Option<String>,
    version: Option<String>,
    enabled: bool,
}

/// Whether a plugin can be installed, or the first reason why not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Install {
    Yes,
    /// Kept outside the marketplace's repository, and not downloaded yet.
    Unchecked,
    Extras,
    /// Its only extra is that it asks for settings.
    Settings,
    /// Its only extras are other plugins it needs, and perhaps settings.
    Dependencies,
    Empty,
    /// Kept somewhere the Hub does not download from.
    Source,
    Unreadable,
    /// The store has one of this name from another marketplace.
    SameName,
}

/// A plugin in one agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum State {
    On,
    Off,
    /// Someone else's plugin of this name.
    OutsideOn,
    OutsideOff,
    /// This Hub's, but the store does not have it any more.
    Leftover,
    /// The agent would not load one of its MCP servers.
    CantUse,
    Unavailable,
    /// The agent's plugins could not be read.
    Unknown,
}

/// An agent, and what it said of its plugins.
struct Asked {
    view: AgentView,
    /// `None` when it is not available.
    driver: Option<Driver>,
    /// Empty too when they could not be read.
    plugins: Vec<InAgent>,
}

/// What is in a plugin, wherever that was found.
struct Content {
    version: Option<String>,
    description: Option<String>,
    skills: usize,
    mcp: BTreeMap<String, Value>,
    extras: Vec<String>,
    claude_only_text: bool,
}

/// A plugin a marketplace offers.
struct Offered {
    marketplace: String,
    name: String,
    description: Option<String>,
    /// `Err` says why nobody knows.
    content: Result<Content, Install>,
}

impl Plugins {
    /// Poll this on a Tokio worker: it runs the agents' CLIs, which end when it is dropped.
    pub(crate) async fn list(&self) -> Result<List, String> {
        let inner = &self.0;
        let (agents, read) = tokio::join!(ask_agents(inner), read_folders(inner));
        let (agents, (marketplaces, offered, installed)) = (agents?, read?);

        let mut plugins: Vec<PluginView> = offered
            .into_iter()
            .map(|offered| view(offered, &installed, &agents))
            .collect();
        let is_listed = |plugin: &&Installed| {
            plugins
                .iter()
                .any(|listed| listed.installed && same_name(&listed.name, &plugin.marker.plugin))
        };
        let gone: Vec<PluginView> = installed
            .iter()
            .filter(|plugin| !is_listed(plugin))
            .map(|plugin| view(as_offered(plugin), &installed, &agents))
            .collect();
        plugins.extend(gone);

        Ok(List {
            git: inner.settings.git.is_some(),
            marketplaces,
            plugins,
            outside: outside(&agents, &installed),
            agents: agents.into_iter().map(|agent| agent.view).collect(),
            jobs: self.jobs(),
        })
    }
}

/// Every agent, by name; none when the home folder is unknown.
async fn ask_agents(inner: &Arc<Inner>) -> Result<Vec<Asked>, String> {
    let Some(env) = inner.settings.agent_env.clone() else {
        return Ok(Vec::new());
    };
    let records = inner.settings.db.call(|c| Ok(registry::records(c))).await?;
    let records = records.map_err(|e| e.to_string())?;
    let shown = {
        let (records, env) = (records.clone(), env.clone());
        // It may run CLIs to see who is signed in.
        tokio::task::spawn_blocking(move || registry::show(records, &env))
            .await
            .map_err(|e| e.to_string())?
    };

    let mut asked: Vec<Asked> = Vec::new();
    let mut asking = JoinSet::new();
    for (at, (agent, record)) in shown.into_iter().zip(records).enumerate() {
        let driver = match agent.status {
            Status::Ok | Status::NotSignedIn => {
                adapters::find(&record.kind).map(|kind| inner.driver(kind))
            }
            Status::CliNotFound | Status::DirMissing => None,
        };
        if let Some(driver) = driver.clone() {
            let (inner, env) = (inner.clone(), env.clone());
            asking.spawn(async move { (at, ask(&inner, &env, &record, &driver).await) });
        }
        asked.push(Asked {
            view: AgentView {
                id: agent.id,
                name: agent.name,
                available: driver.is_some(),
                reason: agent.hint.filter(|_| driver.is_none()),
                error: None,
            },
            driver,
            plugins: Vec::new(),
        });
    }
    while let Some(answer) = asking.join_next().await {
        let (at, answer) = answer.map_err(|e| e.to_string())?;
        match answer {
            Ok(plugins) => asked[at].plugins = plugins,
            Err(message) => asked[at].view.error = Some(message),
        }
    }
    Ok(asked)
}

async fn ask(
    inner: &Inner,
    env: &AgentEnv,
    record: &Record,
    driver: &Driver,
) -> Result<Vec<InAgent>, String> {
    let ctx = AgentCtx {
        env,
        dir: record.dir.as_deref().map(Path::new),
    };
    let (store, work) = (inner.store(), inner.work());
    let hub = Hub {
        id: &inner.hub_id,
        market: &inner.market,
        store: &store,
        work: &work,
    };
    let listed = driver.get().list(ctx, hub).await;
    listed.map_err(|e| e.message)
}

type Folders = (Vec<MarketplaceView>, Vec<Offered>, Vec<Installed>);

/// The marketplaces, what they offer, and what the store holds.
async fn read_folders(inner: &Arc<Inner>) -> Result<Folders, String> {
    // Before the rows are read: a refresh changes both, with the shelf held.
    let shelf = inner.read_shelf().await;
    let inner = inner.clone();
    tokio::task::spawn_blocking(move || {
        let _shelf = shelf;
        let db = &inner.settings.db;
        let (rows, mut checks) =
            db.call_blocking(|c| Ok((marketplaces::rows(c)?, marketplaces::checks(c)?)))?;
        let mut offered = Vec::new();
        let mut views = Vec::new();
        inner
            .inspected()
            .retain(|id, _| rows.iter().any(|row| row.id == *id));
        for row in rows {
            let checks = checks.remove(&row.id).unwrap_or_default();
            let error = match offers(&inner, &row, checks) {
                Ok(more) => {
                    offered.extend(more);
                    None
                }
                Err(why) => Some(why),
            };
            views.push(MarketplaceView {
                id: row.id,
                name: row.name,
                url: row.url,
                refreshed_at: rfc3339(row.refreshed_at),
                error,
            });
        }
        Ok((views, offered, package::installed(&inner.store())))
    })
    .await
    .map_err(|e| e.to_string())?
}

fn rfc3339(unix: i64) -> String {
    let format = format_description!("[year]-[month]-[day]T[hour]:[minute]:[second]Z");
    OffsetDateTime::from_unix_timestamp(unix)
        .ok()
        .and_then(|at| at.format(format).ok())
        .unwrap_or_default()
}

fn offers(
    inner: &Inner,
    row: &Row,
    mut checks: HashMap<String, Checked>,
) -> Result<Vec<Offered>, String> {
    let root = inner.marketplaces().join(&row.id);
    let marketplace = read_marketplace(&root).map_err(|e| mask(&why_not_read(e)))?;
    let offered = marketplace.plugins.into_iter().map(|entry| {
        let content = match &entry.source {
            Source::Unsupported => Err(Install::Source),
            Source::Git { .. } => match checks.remove(&entry.name) {
                Some(check) => Ok(check.into()),
                None => Err(Install::Unchecked),
            },
            Source::Path(path) => match look(inner, row, folder_of(&root, path), &entry) {
                Ok(found) => Ok(Content::from(&*found)),
                Err(why) => {
                    let what = format!("plugin {} of {}", mask(&entry.name), row.name);
                    let line = format!("{what} cannot be read: {}", mask(&why));
                    inner.settings.log.error(&line);
                    Err(Install::Unreadable)
                }
            },
        };
        Offered {
            marketplace: row.id.clone(),
            name: entry.name,
            description: entry.description,
            content,
        }
    });
    Ok(offered.collect())
}

/// `path` in the repository at `root`, not resolved: [`inspect`] checks that no link on the way
/// leads out, which it can only tell from the path as the marketplace names it.
fn folder_of(root: &Path, path: &str) -> PathBuf {
    match path {
        "" => root.to_path_buf(),
        path => root.join(path),
    }
}

/// [`inspect`], once for each commit. What fails is tried again every time.
fn look(
    inner: &Inner,
    row: &Row,
    dir: PathBuf,
    entry: &Entry,
) -> Result<Arc<inspect::Found>, String> {
    let known = {
        let mut inspected = inner.inspected();
        let known = inspected.entry(row.id.clone()).or_default();
        if known.commit != row.commit {
            *known = Inspected {
                commit: row.commit.clone(),
                found: HashMap::new(),
            };
        }
        known.found.get(&entry.name).cloned()
    };
    if let Some(found) = known {
        return Ok(found);
    }
    let found = Arc::new(inspect(&dir, entry)?);
    if let Some(known) = inner.inspected().get_mut(&row.id)
        && known.commit == row.commit
    {
        known.found.insert(entry.name.clone(), found.clone());
    }
    Ok(found)
}

impl From<&inspect::Found> for Content {
    fn from(found: &inspect::Found) -> Content {
        Content {
            version: found.version.clone(),
            description: found.description.clone(),
            skills: found.skills.len(),
            mcp: found.mcp.clone(),
            extras: found.extras.iter().map(|extra| extra.to_string()).collect(),
            claude_only_text: found.claude_only_text,
        }
    }
}

/// `plugin_checks.result`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Checked {
    extras: Vec<String>,
    version: Option<String>,
    skills: usize,
    mcp: BTreeMap<String, Value>,
    claude_only_text: bool,
}

impl From<Checked> for Content {
    fn from(checked: Checked) -> Content {
        Content {
            version: checked.version,
            description: None,
            skills: checked.skills,
            mcp: checked.mcp,
            extras: checked.extras,
            claude_only_text: checked.claude_only_text,
        }
    }
}

/// An installed plugin its marketplace does not offer any more, or that cannot be read there.
fn as_offered(plugin: &Installed) -> Offered {
    Offered {
        marketplace: plugin.marker.marketplace.clone(),
        name: plugin.marker.plugin.clone(),
        description: plugin.description.clone(),
        content: Ok(Content {
            version: None,
            description: None,
            skills: plugin.skills,
            mcp: plugin.mcp.clone(),
            extras: Vec::new(),
            claude_only_text: plugin.claude_only_text,
        }),
    }
}

fn view(offered: Offered, installed: &[Installed], agents: &[Asked]) -> PluginView {
    let in_store = in_store(installed, &offered.name);
    let own = in_store.filter(|plugin| plugin.marker.marketplace == offered.marketplace);
    let install = match &offered.content {
        Err(why @ (Install::Source | Install::Unreadable)) => *why,
        Ok(content) if !content.extras.is_empty() => because_of(&content.extras),
        Ok(content) if content.skills == 0 && content.mcp.is_empty() => Install::Empty,
        _ if in_store.is_some() && own.is_none() => Install::SameName,
        Err(why) => *why,
        Ok(_) => Install::Yes,
    };
    let content = offered.content.ok();
    let mcp = match own {
        Some(plugin) => Some(&plugin.mcp),
        None => content.as_ref().map(|content| &content.mcp),
    };
    let states = agents
        .iter()
        .map(|agent| StateView {
            id: agent.view.id.clone(),
            state: state(agent, &offered.name, own.is_some(), in_store.is_some(), mcp),
        })
        .collect();
    PluginView {
        agents: states,
        install,
        installed: own.is_some(),
        // An installed one is shown as it is, not as a newer one would be.
        version: match own {
            Some(plugin) => plugin.version.clone(),
            None => content.as_ref().and_then(|content| content.version.clone()),
        },
        skills: match own {
            Some(plugin) => Some(plugin.skills),
            None => content.as_ref().map(|content| content.skills),
        },
        mcp_servers: mcp.map(BTreeMap::len),
        claude_only_text: match own {
            Some(plugin) => Some(plugin.claude_only_text),
            None => content.as_ref().map(|content| content.claude_only_text),
        },
        description: content
            .as_ref()
            .and_then(|content| content.description.clone())
            .or(offered.description),
        extras: content.map(|content| content.extras).unwrap_or_default(),
        marketplace: offered.marketplace,
        name: match own {
            Some(plugin) => plugin.marker.plugin.clone(),
            None => offered.name,
        },
    }
}

fn in_store<'a>(installed: &'a [Installed], name: &str) -> Option<&'a Installed> {
    let is_it = |plugin: &&Installed| same_name(&plugin.marker.plugin, name);
    installed.iter().find(is_it)
}

fn because_of(extras: &[String]) -> Install {
    let only = |names: &[&str]| extras.iter().all(|extra| names.contains(&extra.as_str()));
    if only(&[inspect::SETTINGS]) {
        Install::Settings
    } else if only(&[inspect::SETTINGS, inspect::DEPENDENCIES]) {
        Install::Dependencies
    } else {
        Install::Extras
    }
}

/// The plugin `name` in `agent`. `installed` says whether the store has this very plugin,
/// `in_store` whether it has any of this name.
fn state(
    agent: &Asked,
    name: &str,
    installed: bool,
    in_store: bool,
    mcp: Option<&BTreeMap<String, Value>>,
) -> State {
    let driver = match &agent.driver {
        Some(driver) if agent.view.error.is_none() => driver,
        // Nothing to say about one that is not installed.
        _ if !installed => return State::Off,
        Some(_) => return State::Unknown,
        None => return State::Unavailable,
    };
    let find = |ours: bool| {
        let mut plugins = agent.plugins.iter();
        plugins.find(|plugin| plugin.ours == ours && same_name(&plugin.name, name))
    };
    let (own, other) = (find(true), find(false));
    match (own, other) {
        (Some(own), _) if installed && own.enabled => State::On,
        (Some(_), _) if installed => State::Off,
        (_, Some(other)) if other.enabled => State::OutsideOn,
        (_, Some(_)) => State::OutsideOff,
        (Some(_), None) if !in_store => State::Leftover,
        _ if mcp.is_some_and(|mcp| !driver.get().usable(mcp)) => State::CantUse,
        _ => State::Off,
    }
}

/// Every plugin in the agents that is not one the store holds.
fn outside(agents: &[Asked], installed: &[Installed]) -> Vec<OutsideView> {
    let mut found = Vec::new();
    for agent in agents {
        let is_outside =
            |plugin: &&InAgent| !plugin.ours || in_store(installed, &plugin.name).is_none();
        let mut plugins: Vec<&InAgent> = agent.plugins.iter().filter(is_outside).collect();
        plugins.sort_by_key(|plugin| (plugin.name.to_lowercase(), plugin.marketplace.clone()));
        found.extend(plugins.into_iter().map(|plugin| OutsideView {
            agent: agent.view.id.clone(),
            name: plugin.name.clone(),
            marketplace: plugin.marketplace.clone(),
            version: plugin.version.clone(),
            enabled: plugin.enabled,
        }));
    }
    found
}
