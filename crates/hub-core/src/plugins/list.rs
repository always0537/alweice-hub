//! `GET /api/plugins`: every plugin the marketplaces offer and the store holds, and what each
//! agent says of it.
//!
//! What is installed is what the store holds. Whether it is on is what the Hub has set
//! ([`super::settings`], ADR-64-1), but this list says what the agents have right now, so it asks
//! every one of them each time, all at once; [`super::hub_list`] asks none. An agent or a
//! marketplace that cannot be read says so itself and does not stop the others.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hub_agent::plugins::{Found as InAgent, Marker};
use hub_agent::quota::mask;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use time::OffsetDateTime;
use time::macros::format_description;

use super::agents::{AgentView, Asked, ask_agents};
use super::folder::same_name;
use super::inspect::{self, inspect};
use super::market::{Entry, Source, read_marketplace};
use super::marketplaces::{self, Row, why_not_read};
use super::own_copies::{MoveView, Target, leaving, look_for_saved_data, others, own_views};
use super::package::{self, Installed};
use super::pending::{self, Pending};
use super::service::{Inner, Plugins, Progress, Task};
use super::settle::is_old;

/// What was found in the plugins of a marketplace at one commit, by the plugin's name.
#[derive(Default)]
pub(super) struct Inspected {
    commit: String,
    found: HashMap<String, Arc<inspect::Found>>,
    /// The [`package::content_id`] of the installed ones, by the name they are installed under.
    ids: HashMap<String, String>,
}

/// The ids of installed plugins whose marker has none, each with that marker, by the plugin's
/// name. Not written into the marker: it would look like another one to the agents' copies.
pub(super) type PackedIds = HashMap<String, (Marker, String)>;

/// The body of `GET /api/plugins`.
#[derive(Serialize)]
pub(crate) struct List {
    git: bool,
    agents: Vec<AgentView>,
    marketplaces: Vec<MarketplaceView>,
    plugins: Vec<PluginView>,
    outside: Vec<OutsideView>,
    #[serde(flatten)]
    progress: Progress,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct MarketplaceView {
    pub id: String,
    pub name: String,
    url: String,
    refreshed_at: String,
    error: Option<String>,
}

#[derive(Serialize)]
struct PluginView {
    #[serde(flatten)]
    plugin: Shown,
    agents: Vec<StateView>,
    /// Set when the Hub can have the plugin and an agent has a copy that is the user's own.
    #[serde(rename = "move")]
    to_move: Option<MoveView>,
}

/// What there is to say of a plugin without asking an agent.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Shown {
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
    update: Option<Update>,
    /// Why nobody could look for a newer one, where it is kept outside the marketplace.
    update_error: Option<String>,
}

/// What the marketplace has in place of the installed plugin.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Update {
    version: Option<String>,
    /// Why it cannot be installed.
    blocked: Option<Install>,
    extras: Vec<String>,
    /// How many MCP servers it has that the installed one does not.
    adds_mcp_servers: usize,
}

impl Update {
    pub fn can_install(&self) -> bool {
        self.blocked.is_none()
    }
}

#[derive(Serialize)]
struct StateView {
    id: String,
    state: State,
    /// Set when the agent, or the folder its projects have the plugin on with, has not got what
    /// the store holds.
    old: Option<Old>,
    pending: Option<PendingView>,
}

#[derive(Serialize)]
struct Old {
    /// `None` when nobody knows, and when it is the same as the store's.
    version: Option<String>,
}

/// What a job left undone.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PendingView {
    /// Whether the user's own copy is still there, beside the Hub's.
    own_left: bool,
    error: Option<String>,
}

/// Whose a plugin is that is not one the store holds.
#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Whose {
    Own,
    OtherHub,
    /// This Hub installed it, but the store does not have it any more.
    Leftover,
}

#[derive(Serialize)]
struct OutsideView {
    agent: String,
    kind: Whose,
    name: String,
    marketplace: Option<String>,
    version: Option<String>,
    enabled: bool,
}

/// Whether a plugin can be installed, or the first reason why not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Install {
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
pub(super) enum State {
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

/// What is in a plugin, wherever that was found.
pub(super) struct Content {
    version: Option<String>,
    description: Option<String>,
    skills: usize,
    pub mcp: BTreeMap<String, Value>,
    pub extras: Vec<String>,
    claude_only_text: bool,
}

/// A plugin a marketplace offers.
pub(super) struct Offered {
    pub marketplace: String,
    pub name: String,
    description: Option<String>,
    /// `Err` says why nobody knows.
    pub content: Result<Content, Install>,
    update: Option<Update>,
    update_error: Option<String>,
}

impl Offered {
    /// This very plugin, when the store has it.
    pub fn installed<'a>(&self, installed: &'a [Installed]) -> Option<&'a Installed> {
        let there = in_store(installed, &self.name);
        there.filter(|plugin| plugin.marker.marketplace == self.marketplace)
    }

    /// The MCP servers of what the store has (`own`), else of what is offered; `None` when nobody
    /// knows them.
    pub fn mcp<'a>(&'a self, own: Option<&'a Installed>) -> Option<&'a BTreeMap<String, Value>> {
        match own {
            Some(plugin) => Some(&plugin.mcp),
            None => self.content.as_ref().ok().map(|content| &content.mcp),
        }
    }

    /// Whether it can be installed. `own` is what the store has of it.
    pub fn install(&self, own: Option<&Installed>, installed: &[Installed]) -> Install {
        let is_taken = own.is_none() && in_store(installed, &self.name).is_some();
        installable(&self.content, is_taken)
    }

    /// An installed one is of the version it is, not of the one that is offered.
    pub fn version(&self, own: Option<&Installed>) -> Option<String> {
        match own {
            Some(plugin) => plugin.version.clone(),
            None => {
                let content = self.content.as_ref().ok();
                content.and_then(|content| content.version.clone())
            }
        }
    }
}

impl Plugins {
    /// Poll this on a Tokio worker: it runs the agents' CLIs, which end when it is dropped.
    pub(crate) async fn list(&self) -> Result<List, String> {
        let inner = &self.0;
        let (agents, read) = tokio::join!(ask_agents(inner, None), read_folders(inner));
        let (agents, mut folders) = (agents?, read?);
        let rows = folders.rows();
        let Folders {
            marketplaces,
            installed,
            old,
            ..
        } = folders;
        let known = Known {
            installed: &installed,
            agents: &agents,
            old: &old,
            left: &left_undone(inner).await?,
            marketplaces: &marketplaces,
        };

        let mut plugins: Vec<PluginView> = rows.iter().map(|row| view(row, &known)).collect();
        let to_move = plugins.iter_mut().filter_map(|plugin| {
            let row = plugin.to_move.as_mut()?;
            Some((plugin.plugin.name.clone(), row))
        });
        look_for_saved_data(inner, &agents, to_move.collect()).await?;

        Ok(List {
            git: inner.settings.git.is_some(),
            marketplaces,
            plugins,
            outside: outside(&agents, &installed),
            agents: agents.into_iter().map(|agent| agent.view).collect(),
            progress: self.progress(),
        })
    }
}

/// The marketplaces, what they offer, and what the store holds.
pub(super) struct Folders {
    pub marketplaces: Vec<MarketplaceView>,
    pub offered: Vec<Offered>,
    pub installed: Vec<Installed>,
    /// The installed plugins whose folder for projects is from an earlier packing.
    old: HashSet<String>,
}

impl Folders {
    /// Takes every plugin there is something to say of: those that are offered, and after them the
    /// installed ones that are not any more.
    pub fn rows(&mut self) -> Vec<Offered> {
        let mut rows = std::mem::take(&mut self.offered);
        let is_offered = |plugin: &&Installed| {
            let mut own = rows.iter().filter_map(|row| row.installed(&self.installed));
            own.any(|own| same_name(&own.marker.plugin, &plugin.marker.plugin))
        };
        let gone = self.installed.iter().filter(|plugin| !is_offered(plugin));
        let gone: Vec<Offered> = gone.map(as_offered).collect();
        rows.extend(gone);
        rows
    }

    /// Everything that can be moved to the Hub as far as its marketplace goes: what is offered, and
    /// what the store has of a marketplace that does not offer it any more by that very name, or
    /// cannot be read.
    pub fn movable(&mut self) -> Vec<Offered> {
        let mut rows = std::mem::take(&mut self.offered);
        for plugin in &self.installed {
            let Marker {
                plugin: name,
                marketplace,
                ..
            } = &plugin.marker;
            let is_known = self.marketplaces.iter().any(|m| m.id == *marketplace);
            let is_it = |row: &Offered| row.name == *name && row.marketplace == *marketplace;
            if is_known && !rows.iter().any(is_it) {
                rows.push(as_offered(plugin));
            }
        }
        rows
    }
}

/// What the rows of the plugins are made from.
struct Known<'a> {
    installed: &'a [Installed],
    agents: &'a [Asked],
    old: &'a HashSet<String>,
    left: &'a [Pending],
    marketplaces: &'a [MarketplaceView],
}

/// What is still to be done and no job is about to do.
async fn left_undone(inner: &Inner) -> Result<Vec<Pending>, String> {
    // Before the rows are read: a job that ends in between has deleted its rows by then.
    let tasks = inner.lock().unfinished_tasks();
    let mut left = inner.settings.db.call(|c| pending::all(c)).await?;
    left.retain(|row| !is_in_hand(&tasks, row));
    Ok(left)
}

/// Whether one of `tasks`, which are not finished, does what `row` says is still to be done.
pub(super) fn is_in_hand(tasks: &[Task], row: &Pending) -> bool {
    tasks.iter().any(|task| task.settles(row))
}

pub(super) async fn read_folders(inner: &Arc<Inner>) -> Result<Folders, String> {
    // Before the rows are read: a refresh changes both, with the shelf held.
    let shelf = inner.read_shelf().await;
    let inner = inner.clone();
    tokio::task::spawn_blocking(move || {
        let _shelf = shelf;
        let db = &inner.settings.db;
        let (rows, mut checks) =
            db.call_blocking(|c| Ok((marketplaces::rows(c)?, marketplaces::checks(c)?)))?;
        let installed = package::installed(&inner.store());
        let mut offered = Vec::new();
        let mut views = Vec::new();
        inner
            .inspected()
            .retain(|id, _| rows.iter().any(|row| row.id == *id));
        for row in rows {
            let checks = checks.remove(&row.id).unwrap_or_default();
            let error = match offers(&inner, &row, checks, &installed) {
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
        let folders = inner.switch_folders();
        let names = installed.iter().map(|plugin| &plugin.marker.plugin);
        let old = names.filter(|name| folders.has_old_on(name)).cloned();
        Ok(Folders {
            marketplaces: views,
            offered,
            old: old.collect(),
            installed,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

pub(super) fn rfc3339(unix: i64) -> String {
    let format = format_description!("[year]-[month]-[day]T[hour]:[minute]:[second]Z");
    OffsetDateTime::from_unix_timestamp(unix)
        .ok()
        .and_then(|at| at.format(format).ok())
        .unwrap_or_default()
}

fn offers(
    inner: &Inner,
    row: &Row,
    checks: HashMap<String, Checked>,
    installed: &[Installed],
) -> Result<Vec<Offered>, String> {
    let root = inner.marketplaces().join(&row.id);
    let marketplace = read_marketplace(&root).map_err(|e| mask(&why_not_read(e)))?;
    let offered = marketplace.plugins.into_iter().map(|entry| {
        let check = checks.get(&entry.name);
        let content = content_of(inner, row, &entry, check);
        let own =
            in_store(installed, &entry.name).filter(|plugin| plugin.marker.marketplace == row.id);
        let is_far = matches!(entry.source, Source::Git { .. });
        Offered {
            marketplace: row.id.clone(),
            update_error: own
                .filter(|_| is_far)
                .and_then(|_| inner.lock().checks.error_of(&row.id, &entry.name)),
            update: own.and_then(|own| update(inner, row, &entry, check, &content, own)),
            name: entry.name,
            description: entry.description,
            content,
        }
    });
    Ok(offered.collect())
}

/// What is in the plugin `entry` of the marketplace `row`, or why nobody knows; `check` is what
/// was found the last time it was downloaded. Blocks.
pub(super) fn content_of(
    inner: &Inner,
    row: &Row,
    entry: &Entry,
    check: Option<&Checked>,
) -> Result<Content, Install> {
    let path = match &entry.source {
        Source::Unsupported => return Err(Install::Source),
        Source::Git { .. } => return check.map(Content::from).ok_or(Install::Unchecked),
        Source::Path(path) => path,
    };
    let dir = folder_of(&inner.marketplaces().join(&row.id), path);
    match look(inner, row, &dir, entry) {
        Ok(found) => Ok(Content::from(&*found)),
        Err(why) => {
            log_unreadable(inner, &entry.name, &row.name, &why);
            Err(Install::Unreadable)
        }
    }
}

fn log_unreadable(inner: &Inner, plugin: &str, marketplace: &str, why: &str) {
    let what = format!("plugin {} of {marketplace}", mask(plugin));
    let line = format!("{what} cannot be read: {}", mask(why));
    inner.settings.log.error(&line);
}

/// What the marketplace `row` has in place of the installed `own`; `None` when that is the same,
/// or nobody has looked. `content` is what is in the entry's plugin. Blocks.
pub(super) fn update(
    inner: &Inner,
    row: &Row,
    entry: &Entry,
    check: Option<&Checked>,
    content: &Result<Content, Install>,
    own: &Installed,
) -> Option<Update> {
    let is_far = matches!(entry.source, Source::Git { .. });
    if is_far && !check.is_some_and(Checked::is_whole) {
        return None;
    }
    // One that cannot be installed is always another one: what stops it can be something that is
    // not packed, and so not in the id.
    let blocked = match installable(content, false) {
        Install::Yes => {
            let id = match &entry.source {
                Source::Path(path) => {
                    let dir = folder_of(&inner.marketplaces().join(&row.id), path);
                    offered_id(inner, row, &dir, entry, &own.marker.plugin)
                }
                _ => check.and_then(|check| check.content.clone()),
            };
            match id {
                Some(id) if installed_id(inner, own).is_none_or(|own| own == id) => return None,
                Some(_) => None,
                None => Some(Install::Unreadable),
            }
        }
        why => Some(why),
    };
    let content = content.as_ref().ok();
    let is_new = |server: &&String| !own.mcp.contains_key(*server);
    Some(Update {
        version: content.and_then(|content| content.version.clone()),
        blocked,
        extras: content.map_or(Vec::new(), |content| content.extras.clone()),
        adds_mcp_servers: content.map_or(0, |content| content.mcp.keys().filter(is_new).count()),
    })
}

/// The id of the plugin in `dir`, installed under `name`: made once for each commit. `None` when
/// it cannot be packed.
fn offered_id(inner: &Inner, row: &Row, dir: &Path, entry: &Entry, name: &str) -> Option<String> {
    let known = |inspected: &Inspected| inspected.commit == row.commit;
    if let Some(inspected) = inner.inspected().get(&row.id).filter(|i| known(i))
        && let Some(id) = inspected.ids.get(name)
    {
        return Some(id.clone());
    }
    let made = look(inner, row, dir, entry)
        .and_then(|found| package::content_id(dir, entry, name, &found));
    match made {
        Ok(id) => {
            if let Some(inspected) = inner.inspected().get_mut(&row.id).filter(|i| known(i)) {
                inspected.ids.insert(name.to_string(), id.clone());
            }
            Some(id)
        }
        Err(why) => {
            log_unreadable(inner, name, &row.name, &why);
            None
        }
    }
}

/// The id of what the store holds; `None` when its marker has none and its files cannot be read.
fn installed_id(inner: &Inner, plugin: &Installed) -> Option<String> {
    let marker = &plugin.marker;
    if marker.content.is_some() {
        return marker.content.clone();
    }
    if let Some((of, id)) = inner.packed_ids().get(&marker.plugin)
        && of == marker
    {
        return Some(id.clone());
    }
    match package::packed_id(&inner.store(), marker) {
        Ok(id) => {
            let kept = (marker.clone(), id.clone());
            inner.packed_ids().insert(marker.plugin.clone(), kept);
            Some(id)
        }
        Err(why) => {
            log_unreadable(inner, &marker.plugin, "the store", &why);
            None
        }
    }
}

/// `path` in the repository at `root`, not resolved: [`inspect`] checks that no link on the way
/// leads out, which it can only tell from the path as the marketplace names it.
pub(super) fn folder_of(root: &Path, path: &str) -> PathBuf {
    match path {
        "" => root.to_path_buf(),
        path => root.join(path),
    }
}

/// [`inspect`], once for each commit. What fails is tried again every time.
pub(super) fn look(
    inner: &Inner,
    row: &Row,
    dir: &Path,
    entry: &Entry,
) -> Result<Arc<inspect::Found>, String> {
    let known = {
        let mut inspected = inner.inspected();
        let known = inspected.entry(row.id.clone()).or_default();
        if known.commit != row.commit {
            *known = Inspected {
                commit: row.commit.clone(),
                ..Inspected::default()
            };
        }
        known.found.get(&entry.name).cloned()
    };
    if let Some(found) = known {
        return Ok(found);
    }
    let found = Arc::new(inspect(dir, entry)?);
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

/// `plugin_checks.result`. The last three are missing in what an older Hub wrote.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Checked {
    extras: Vec<String>,
    version: Option<String>,
    skills: usize,
    mcp: BTreeMap<String, Value>,
    claude_only_text: bool,
    /// Its [`package::content_id`]; `None` when it cannot be packed.
    content: Option<String>,
    /// The commit of the plugin's own repository.
    commit: Option<String>,
    /// The [`Entry::id`] it was found by.
    entry: Option<String>,
}

impl Checked {
    /// What `found` says of the plugin `entry` in `dir`, whose repository is at `commit`; `name`
    /// is the one it is installed under, or will be. Blocks.
    pub fn new(
        dir: &Path,
        entry: &Entry,
        name: &str,
        found: &inspect::Found,
        commit: String,
    ) -> Checked {
        let content = Content::from(found);
        let id = found
            .can_install()
            .then(|| package::content_id(dir, entry, name, found));
        Checked {
            content: id.and_then(Result::ok),
            commit: Some(commit),
            entry: Some(entry.id()),
            extras: content.extras,
            version: content.version,
            skills: content.skills,
            mcp: content.mcp,
            claude_only_text: content.claude_only_text,
        }
    }

    /// Whether it says what is needed to tell if there is a newer one.
    pub fn is_whole(&self) -> bool {
        self.commit.is_some()
    }

    /// Whether it was found by `entry` as it is now.
    pub fn is_of(&self, entry: &Entry) -> bool {
        self.entry == Some(entry.id())
    }
}

impl From<&Checked> for Content {
    fn from(checked: &Checked) -> Content {
        Content {
            version: checked.version.clone(),
            description: None,
            skills: checked.skills,
            mcp: checked.mcp.clone(),
            extras: checked.extras.clone(),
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
        update: None,
        update_error: None,
    }
}

/// `own` is what the store has of it.
pub(super) fn show(offered: &Offered, own: Option<&Installed>, installed: &[Installed]) -> Shown {
    let content = offered.content.as_ref().ok();
    Shown {
        marketplace: offered.marketplace.clone(),
        name: own
            .map_or(&offered.name, |plugin| &plugin.marker.plugin)
            .clone(),
        description: content
            .and_then(|content| content.description.clone())
            .or_else(|| offered.description.clone()),
        version: offered.version(own),
        skills: match own {
            Some(plugin) => Some(plugin.skills),
            None => content.map(|content| content.skills),
        },
        mcp_servers: offered.mcp(own).map(BTreeMap::len),
        claude_only_text: match own {
            Some(plugin) => Some(plugin.claude_only_text),
            None => content.map(|content| content.claude_only_text),
        },
        install: offered.install(own, installed),
        extras: content.map_or(Vec::new(), |content| content.extras.clone()),
        installed: own.is_some(),
        update: offered.update.clone(),
        update_error: offered.update_error.clone(),
    }
}

fn view(offered: &Offered, known: &Known) -> PluginView {
    let own = offered.installed(known.installed);
    let is_in_store = in_store(known.installed, &offered.name).is_some();
    let mcp = offered.mcp(own);
    let plugin = show(offered, own, known.installed);
    let states = known
        .agents
        .iter()
        .map(|agent| StateView {
            id: agent.view.id.clone(),
            state: state(agent, &offered.name, own.is_some(), is_in_store, mcp),
            old: own.and_then(|own| old(agent, own, known.old.contains(&own.marker.plugin))),
            pending: own.and_then(|own| pending_of(agent, own, known.left)),
        })
        .collect();
    let unchecked = own.is_none() && plugin.install == Install::Unchecked;
    let can_have_it = own.is_some() || unchecked || plugin.install == Install::Yes;
    let mut marketplaces = known.marketplaces.iter();
    let from = marketplaces.find(|from| from.id == offered.marketplace);
    let to_move = from.filter(|_| can_have_it).and_then(|from| {
        let target = Target {
            name: &plugin.name,
            from: &from.name,
            mcp,
        };
        let agents = own_views(known.agents, &target);
        let others = others(known.agents, &target).filter(|_| own.is_none());
        let others = others.map(|agent| agent.view.id.clone()).collect();
        (!agents.is_empty()).then(|| MoveView {
            version: plugin.version.clone(),
            unchecked,
            agents,
            others,
        })
    });
    PluginView {
        plugin,
        agents: states,
        to_move,
    }
}

/// `has_old_folder`: the folder for projects is from an earlier packing.
fn old(agent: &Asked, own: &Installed, has_old_folder: bool) -> Option<Old> {
    let driver = agent.driver.as_ref();
    let driver = driver.filter(|_| agent.view.error.is_none())?;
    let name = &own.marker.plugin;
    let ours = agent.plugin(name, true);
    if let Some(there) = ours.filter(|there| is_old(driver, there, &own.marker)) {
        let is_told = |version: &String| {
            !package::is_no_version(version) && Some(version) != own.version.as_ref()
        };
        return Some(Old {
            version: there.version.clone().filter(is_told),
        });
    }
    let is_outside = ours.is_none() && agent.plugin(name, false).is_some();
    let is_old = has_old_folder && driver.get().uses_folders() && !is_outside;
    is_old.then_some(Old { version: None })
}

fn pending_of(agent: &Asked, own: &Installed, left: &[Pending]) -> Option<PendingView> {
    let is_it =
        |row: &&Pending| row.agent == agent.view.id && same_name(&row.plugin, &own.marker.plugin);
    let name = &own.marker.plugin;
    left.iter().find(is_it).map(|row| PendingView {
        own_left: row.own.as_ref().is_some_and(|from| {
            agent.plugin(name, true).is_some() && leaving(agent, name, from).is_some()
        }),
        error: row.error.clone(),
    })
}

/// `is_taken`: the store has a plugin of this name from another marketplace.
pub(super) fn installable(content: &Result<Content, Install>, is_taken: bool) -> Install {
    match content {
        Err(why @ (Install::Source | Install::Unreadable)) => *why,
        Ok(content) if !content.extras.is_empty() => because_of(&content.extras),
        Ok(content) if content.skills == 0 && content.mcp.is_empty() => Install::Empty,
        _ if is_taken => Install::SameName,
        Err(why) => *why,
        Ok(_) => Install::Yes,
    }
}

pub(super) fn in_store<'a>(installed: &'a [Installed], name: &str) -> Option<&'a Installed> {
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
pub(super) fn state(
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
    let cant_use = mcp.is_some_and(|mcp| !driver.get().usable(mcp));
    match (agent.plugin(name, true), agent.plugin(name, false)) {
        (Some(_), _) if installed && cant_use => State::CantUse,
        (Some(own), _) if installed && own.enabled => State::On,
        (Some(_), _) if installed => State::Off,
        (_, Some(other)) if other.enabled => State::OutsideOn,
        (_, Some(_)) => State::OutsideOff,
        (Some(_), None) if !in_store => State::Leftover,
        _ if cant_use => State::CantUse,
        _ => State::Off,
    }
}

/// Every plugin in the agents that is not one the store holds.
fn outside(agents: &[Asked], installed: &[Installed]) -> Vec<OutsideView> {
    let of = |agent| {
        let found = outside_of(agent, installed).into_iter();
        found.map(|(plugin, kind)| OutsideView {
            agent: agent.view.id.clone(),
            kind,
            name: plugin.name.clone(),
            marketplace: plugin.marketplace.clone(),
            version: plugin.version.clone(),
            enabled: plugin.enabled,
        })
    };
    agents.iter().flat_map(of).collect()
}

/// Those in `agent`, by name.
pub(super) fn outside_of<'a>(
    agent: &'a Asked,
    installed: &[Installed],
) -> Vec<(&'a InAgent, Whose)> {
    let is_outside =
        |plugin: &&InAgent| !plugin.ours || in_store(installed, &plugin.name).is_none();
    let mut plugins: Vec<&InAgent> = agent.plugins.iter().filter(is_outside).collect();
    plugins.sort_by_key(|plugin| (plugin.name.to_lowercase(), plugin.marketplace.clone()));
    let whose = |plugin: &InAgent| match plugin {
        InAgent { ours: true, .. } => Whose::Leftover,
        plugin if plugin.from_other_hub => Whose::OtherHub,
        _ => Whose::Own,
    };
    let found = plugins.into_iter().map(|plugin| (plugin, whose(plugin)));
    found.collect()
}
