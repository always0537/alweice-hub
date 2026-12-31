use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hub_agent_base::plugins::{Found as InAgent, Marker};
use hub_agent_base::quota::mask;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use time::OffsetDateTime;
use time::macros::format_description;

use super::agents::Asked;
use super::folder::same_name;
use super::inspect::{self, inspect};
use super::market::{Entry, Source, read_marketplace};
use super::marketplaces::{self, Row, why_not_read};
use super::package::{self, Installed};
use super::pending::Pending;
use super::service::{Inner, Task};

#[derive(Default)]
pub(super) struct Inspected {
    commit: String,
    found: HashMap<String, Arc<inspect::Found>>,
    ids: HashMap<String, String>,
}

pub(super) type PackedIds = HashMap<String, (Marker, String)>;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct MarketplaceView {
    pub id: String,
    pub name: String,
    url: String,
    refreshed_at: String,
    auto_update: bool,
    error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Shown {
    marketplace: String,
    name: String,
    description: Option<String>,
    version: Option<String>,
    skills: Option<usize>,
    mcp_servers: Option<usize>,
    claude_only_text: Option<bool>,
    install: Install,
    extras: Vec<String>,
    installed: bool,
    update: Option<Update>,
    update_error: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Update {
    pub version: Option<String>,
    pub blocked: Option<Install>,
    pub extras: Vec<String>,
    adds_mcp_servers: usize,
    #[serde(skip)]
    pub content: Option<String>,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Whose {
    Own,
    OtherHub,
    Leftover,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Install {
    Yes,
    Unchecked,
    Extras,
    Settings,
    Dependencies,
    Empty,
    Source,
    Unreadable,
    SameName,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum State {
    On,
    Off,
    Outside,
    CantUse,
    Unavailable,
    Unknown,
}

pub(super) struct Content {
    version: Option<String>,
    description: Option<String>,
    skills: usize,
    pub mcp: BTreeMap<String, Value>,
    pub extras: Vec<String>,
    claude_only_text: bool,
}

pub(super) struct Offered {
    pub marketplace: String,
    pub name: String,
    description: Option<String>,
    pub content: Result<Content, Install>,
    update: Option<Update>,
    update_error: Option<String>,
}

impl Offered {
    pub fn installed<'a>(&self, installed: &'a [Installed]) -> Option<&'a Installed> {
        let there = in_store(installed, &self.name);
        there.filter(|plugin| plugin.marker.marketplace == self.marketplace)
    }

    pub fn mcp<'a>(&'a self, own: Option<&'a Installed>) -> Option<&'a BTreeMap<String, Value>> {
        match own {
            Some(plugin) => Some(&plugin.mcp),
            None => self.content.as_ref().ok().map(|content| &content.mcp),
        }
    }

    pub fn install(&self, own: Option<&Installed>, installed: &[Installed]) -> Install {
        let is_taken = own.is_none() && in_store(installed, &self.name).is_some();
        installable(&self.content, is_taken)
    }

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

pub(super) struct Folders {
    pub marketplaces: Vec<MarketplaceView>,
    pub offered: Vec<Offered>,
    pub installed: Vec<Installed>,
}

impl Folders {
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

pub(super) fn is_in_hand(tasks: &[Task], row: &Pending) -> bool {
    tasks.iter().any(|task| task.settles(row))
}

pub(super) async fn read_folders(inner: &Arc<Inner>) -> Result<Folders, String> {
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
                auto_update: row.auto_update,
                error,
            });
        }
        Ok(Folders {
            marketplaces: views,
            offered,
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
    let (blocked, id) = match installable(content, false) {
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
                Some(id) => (None, Some(id)),
                None => (Some(Install::Unreadable), None),
            }
        }
        why => (Some(why), None),
    };
    let content = content.as_ref().ok();
    let is_new = |server: &&String| !own.mcp.contains_key(*server);
    Some(Update {
        version: content.and_then(|content| content.version.clone()),
        blocked,
        extras: content.map_or(Vec::new(), |content| content.extras.clone()),
        adds_mcp_servers: content.map_or(0, |content| content.mcp.keys().filter(is_new).count()),
        content: id,
    })
}

pub(super) fn blocked_id(
    inner: &Inner,
    row: &Row,
    entry: &Entry,
    check: Option<&Checked>,
    name: &str,
) -> Option<String> {
    match &entry.source {
        Source::Path(path) => {
            let dir = folder_of(&inner.marketplaces().join(&row.id), path);
            make_id(inner, row, &dir, entry, name).ok()
        }
        Source::Git { .. } => check.and_then(|check| check.blocked_content.clone()),
        Source::Unsupported => None,
    }
}

fn offered_id(inner: &Inner, row: &Row, dir: &Path, entry: &Entry, name: &str) -> Option<String> {
    let made = make_id(inner, row, dir, entry, name);
    made.inspect_err(|why| log_unreadable(inner, name, &row.name, why))
        .ok()
}

fn make_id(
    inner: &Inner,
    row: &Row,
    dir: &Path,
    entry: &Entry,
    name: &str,
) -> Result<String, String> {
    let known = |inspected: &Inspected| inspected.commit == row.commit;
    if let Some(inspected) = inner.inspected().get(&row.id).filter(|i| known(i))
        && let Some(id) = inspected.ids.get(name)
    {
        return Ok(id.clone());
    }
    let found = look(inner, row, dir, entry)?;
    let id = package::content_id(dir, entry, name, &found)?;
    if let Some(inspected) = inner.inspected().get_mut(&row.id).filter(|i| known(i)) {
        inspected.ids.insert(name.to_string(), id.clone());
    }
    Ok(id)
}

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

/// Not resolved: whether a link on the way leads out can only be told from the path as the
/// marketplace names it.
pub(super) fn folder_of(root: &Path, path: &str) -> PathBuf {
    match path {
        "" => root.to_path_buf(),
        path => root.join(path),
    }
}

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

/// The last four are missing in what an older Hub wrote to `plugin_checks.result`.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Checked {
    extras: Vec<String>,
    version: Option<String>,
    skills: usize,
    mcp: BTreeMap<String, Value>,
    claude_only_text: bool,
    content: Option<String>,
    blocked_content: Option<String>,
    commit: Option<String>,
    entry: Option<String>,
}

impl Checked {
    pub fn new(
        dir: &Path,
        entry: &Entry,
        name: &str,
        found: &inspect::Found,
        commit: String,
    ) -> Checked {
        let content = Content::from(found);
        let id = package::content_id(dir, entry, name, found).ok();
        let (id, blocked_id) = match found.can_install() {
            true => (id, None),
            false => (None, id),
        };
        Checked {
            content: id,
            blocked_content: blocked_id,
            commit: Some(commit),
            entry: Some(entry.id()),
            extras: content.extras,
            version: content.version,
            skills: content.skills,
            mcp: content.mcp,
            claude_only_text: content.claude_only_text,
        }
    }

    pub fn is_whole(&self) -> bool {
        self.commit.is_some()
    }

    pub fn is_at(&self, commit: &str) -> bool {
        self.commit.as_deref() == Some(commit)
    }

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

pub(super) fn state(agent: &Asked, name: &str, mcp: &BTreeMap<String, Value>) -> State {
    let driver = match &agent.driver {
        Some(driver) if agent.view.error.is_none() => driver,
        Some(_) => return State::Unknown,
        None => return State::Unavailable,
    };
    let cant_use = !driver.get().usable(mcp);
    match agent.plugin(name, true) {
        Some(_) if cant_use => State::CantUse,
        Some(own) if own.enabled => State::On,
        Some(_) => State::Off,
        None if agent.plugin(name, false).is_some() => State::Outside,
        None if cant_use => State::CantUse,
        None => State::Off,
    }
}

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

#[cfg(test)]
mod tests;
