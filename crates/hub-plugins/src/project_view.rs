//! `GET /api/plugins/sessions/{id}`: the installed plugins as one session's agent has them, and
//! what is set for the session's project. One that is being removed is off there.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use hub_agent_base::quota::mask;
use hub_folders::Project;
use serde::Serialize;

use super::agents::{AgentView, Asked, ask_agents};
use super::folder::same_name;
use super::list::{State, state};
use super::package::{self, Installed};
use super::pending;
use super::project_sync;
use super::projects::{ProjectPlugins, blocking};
use super::service::{Driver, Inner};
use super::settings::{self, Setting};

/// The body, but for `set`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct View {
    /// `None` when nobody can tell which it is.
    project: Option<ProjectView>,
    project_error: Option<String>,
    agent: AgentView,
    plugins: Vec<PluginView>,
    /// Whether the session runs with other switches than it would start with now; for the caller to fill in.
    pub restart: bool,
    /// Everything set for the project, as an agent that starts now is given it; `None` without one.
    #[serde(skip)]
    pub set: Option<BTreeMap<String, bool>>,
}

#[derive(Serialize)]
struct ProjectView {
    name: String,
    root: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PluginView {
    name: String,
    description: Option<String>,
    version: Option<String>,
    skills: usize,
    mcp_servers: usize,
    claude_only_text: bool,
    /// How the agent has it where nothing is set: `on` or `off`; `None` when nobody knows.
    default: Option<&'static str>,
    set: Option<bool>,
    blocked: Option<Blocked>,
}

/// Why a switch would change nothing, the first reason that holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Blocked {
    Unavailable,
    Unknown,
    /// Someone else's plugin of this name.
    Outside,
    CantUse,
    NotInstalled,
    /// Its user turned it off in the agent, which goes before any folder.
    OffInAgent,
    /// The project's own files turn it off.
    Excluded,
    /// The agent cannot load it.
    Unreadable,
}

struct InStore {
    plugin: Installed,
    has_folder: bool,
}

impl ProjectPlugins {
    /// What a session of the agent with the id `agent` in `cwd` shows; `None` when the agent is
    /// gone. Poll this on a Tokio worker: it runs the agent's CLI, and git.
    pub(crate) async fn view(&self, agent: &str, cwd: &Path) -> Result<Option<View>, String> {
        let (asked, project) = tokio::join!(
            ask_agents(&self.inner, Some(agent)),
            self.folders.project_of(cwd)
        );
        let Some(asked) = asked?.pop() else {
            return Ok(None);
        };
        let driver = asked.driver.clone();
        let with_folders = driver.clone().filter(|driver| driver.get().uses_folders());
        let mut installed = self.in_store(with_folders).await?;
        installed.sort_by_key(|there| there.plugin.marker.plugin.to_lowercase());
        let global = self.global(&asked).await?;

        let (project, project_error) = match project {
            Ok(project) => (Some(project), None),
            Err(why) => (None, Some(mask(&why))),
        };
        let mut set = None;
        let mut excluded = Vec::new();
        if let Some(Project { key, top, root, .. }) = &project {
            // As a session gets it: a switch that says on would do nothing while the plugin is being
            // removed.
            let is_set = self.set_in(asked.kind(), key).await?;
            set = Some(self.given(is_set).await?);
            if let Some(driver) = driver {
                let (cwd, top, root) = (cwd.to_path_buf(), top.clone(), root.clone());
                let read = blocking(move || {
                    // The Hub's own files are only in the main checkout, which a session can be in
                    // by another way than git tells: a link, or a short name on Windows.
                    let real = |path: &Path| fs::canonicalize(path).ok();
                    let is_main = top == root || real(&top).is_some_and(|t| real(&root) == Some(t));
                    (driver.get().excluded(&cwd, &top), is_main)
                });
                let is_main;
                (excluded, is_main) = read.await?;
                if is_main && !excluded.is_empty() {
                    let (kind, key) = (asked.kind().to_string(), key.clone());
                    let db = &self.inner.settings.db;
                    let ours = db.call(move |c| project_sync::excluded(c, &kind, &key));
                    let ours = ours.await?;
                    excluded.retain(|name| !ours.contains(name));
                }
            }
        }
        let plugins = installed
            .into_iter()
            .map(|there| view(there, &asked, &global, set.as_ref(), &excluded))
            .collect();
        Ok(Some(View {
            project: project.map(|project| ProjectView {
                name: project.name,
                root: project.top.to_string_lossy().into_owned(),
            }),
            project_error,
            agent: asked.view,
            plugins,
            restart: false,
            set,
        }))
    }

    /// What the Hub's plugins are to be in `agent` wherever a project says nothing, as far as that
    /// is known: what is still to be done goes before what is set.
    async fn global(&self, agent: &Asked) -> Result<Vec<Setting>, String> {
        let db = &self.inner.settings.db;
        // Together: a row that goes becomes what is set.
        let read = db.call(|c| {
            let tx = c.transaction()?;
            Ok((pending::all(&tx)?, settings::all(&tx)?))
        });
        let (left, set) = read.await?;
        let left = left.into_iter().map(|row| Setting {
            agent: row.agent,
            plugin: row.plugin,
            is_on: row.is_on,
        });
        let known = left.chain(set);
        Ok(known.filter(|row| row.agent == agent.view.id).collect())
    }

    /// The installed plugins. With a `driver`, the one the folders are for, a folder that is
    /// missing or from an earlier packing is made first: the agent may have been registered after
    /// the plugin was installed, or the folder in use when it was packed again.
    async fn in_store(&self, driver: Option<Driver>) -> Result<Vec<InStore>, String> {
        let shelf = self.inner.read_shelf().await;
        let (inner, is_needed) = (self.inner.clone(), driver.is_some());
        let found = blocking(move || {
            let _shelf = shelf;
            let found = in_store(&inner);
            let folders = inner.switch_folders();
            let is_old = |there: &InStore| !folders.is_current(&there.plugin.marker.plugin);
            let is_old = is_needed && found.iter().any(is_old);
            (found, is_old)
        });
        let (found, is_old) = found.await?;
        let Some(driver) = driver.filter(|_| is_old) else {
            return Ok(found);
        };
        let shelf = self.inner.write_shelf().await;
        let inner = self.inner.clone();
        blocking(move || {
            let _shelf = shelf;
            let folders = inner.switch_folders();
            // Read again: the shelf was free in between.
            for plugin in package::installed(&inner.store()) {
                let name = &plugin.marker.plugin;
                if !folders.is_current(name)
                    && let Err(why) = folders.make_on(name, driver.get())
                {
                    let line = format!("plugins: {}", mask(&why));
                    inner.settings.log.error(&line);
                }
            }
            in_store(&inner)
        })
        .await
    }
}

/// Blocks; called with the shelf held.
fn in_store(inner: &Inner) -> Vec<InStore> {
    let folders = inner.switch_folders();
    let installed = package::installed(&inner.store()).into_iter();
    let found = installed.map(|plugin| InStore {
        has_folder: folders.has_on(&plugin.marker.plugin),
        plugin,
    });
    found.collect()
}

fn view(
    there: InStore,
    agent: &Asked,
    global: &[Setting],
    set: Option<&BTreeMap<String, bool>>,
    excluded: &[String],
) -> PluginView {
    let plugin = &there.plugin;
    let name = &plugin.marker.plugin;
    let state = state(agent, name, &plugin.mcp);
    let set = set.and_then(|set| set.iter().find(|(there, _)| same_name(there, name)));
    let as_it_is = match state {
        State::On => Some(true),
        State::Off | State::CantUse => Some(false),
        _ => None,
    };
    let has_ours = matches!(state, State::On | State::Off) && agent.plugin(name, true).is_some();
    let global = settings::is_on(global, &agent.view.id, name).filter(|_| has_ours);
    PluginView {
        default: global.or(as_it_is).map(|on| if on { "on" } else { "off" }),
        set: set.map(|(_, on)| *on),
        blocked: blocked(&there, state, agent, excluded),
        skills: plugin.skills,
        mcp_servers: plugin.mcp.len(),
        claude_only_text: plugin.claude_only_text,
        name: there.plugin.marker.plugin,
        description: there.plugin.description,
        version: there.plugin.version,
    }
}

fn blocked(there: &InStore, state: State, agent: &Asked, excluded: &[String]) -> Option<Blocked> {
    match state {
        State::Unavailable => return Some(Blocked::Unavailable),
        State::Unknown => return Some(Blocked::Unknown),
        State::Outside => return Some(Blocked::Outside),
        State::CantUse => return Some(Blocked::CantUse),
        State::On | State::Off => {}
    }
    let name = &there.plugin.marker.plugin;
    let own = agent.plugin(name, true);
    let driver = agent.driver.as_ref();
    let uses_folders = driver.is_some_and(|driver| driver.get().uses_folders());
    if !uses_folders && own.is_none() {
        Some(Blocked::NotInstalled)
    } else if uses_folders && own.is_some_and(|own| !own.enabled) {
        Some(Blocked::OffInAgent)
    } else if excluded.iter().any(|there| same_name(there, name)) {
        Some(Blocked::Excluded)
    } else if own.is_some_and(|own| own.error.is_some()) || (uses_folders && !there.has_folder) {
        Some(Blocked::Unreadable)
    } else {
        None
    }
}
