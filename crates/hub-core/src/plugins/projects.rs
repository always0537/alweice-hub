//! The plugins turned on and off for one project in one agent (PRD-54), kept in the
//! `project_plugins` table. Neither the project's files nor the agent's own settings hold them:
//! an agent is given them when it starts (ADR-54-1).

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use hub_agent::quota::mask;
use hub_agent::session::PluginSwitches;
use hub_agent::{adapters, registry};
use rusqlite::{Connection, params};

use super::list::in_store;
use super::package;
use super::removals;
use super::service::{Driver, Inner, Plugins};
use crate::folders::Folders;

/// What is set for each project, and what an agent is given of it. A clone is the same one.
#[derive(Clone)]
pub(crate) struct ProjectPlugins {
    pub(super) inner: Arc<Inner>,
    pub(super) folders: Arc<Folders>,
}

pub(crate) enum NotSet {
    NoPlugin,
    /// The plugin is being removed.
    Removing,
    /// Why nobody can tell which project it is.
    NoProject(String),
    Failed(String),
}

impl ProjectPlugins {
    pub fn new(plugins: &Plugins, folders: Arc<Folders>) -> ProjectPlugins {
        ProjectPlugins {
            inner: plugins.0.clone(),
            folders,
        }
    }

    /// What the agent with the id `agent` is given when it starts in `cwd`; `None` when nothing
    /// is set there, or nobody can tell which project that is. A plugin that is off is in it
    /// whatever the store holds, and one that is being removed is off. `Err` is why the agent must
    /// not start: it would have a plugin the user turned off. Poll it on a Tokio worker: it runs git.
    pub async fn for_launch(
        &self,
        agent: &str,
        cwd: &Path,
    ) -> Result<Option<PluginSwitches>, String> {
        let id = agent.to_string();
        let mut set = self
            .inner
            .settings
            .db
            .call(move |c| of_agent(c, &id))
            .await?;
        // Without any setting nothing else is looked at, so that starting takes no longer.
        if set.is_empty() {
            return Ok(None);
        }
        let project = match self.folders.project_of(cwd).await {
            Ok(project) => project,
            Err(why) => {
                let line = format!(
                    "A session starts without its project's plugins, as git cannot be read: {}",
                    mask(&why)
                );
                self.inner.settings.log.error(&line);
                return Ok(None);
            }
        };
        let Some(switches) = set.remove(&project.key) else {
            return Ok(None);
        };
        let switches = self.given(switches).await?;
        let off = switches.iter().filter(|(_, on)| !**on);
        let off: Vec<String> = off.map(|(name, _)| name.clone()).collect();
        self.check_off(agent, off).await?;
        Ok(Some(PluginSwitches {
            market: self.inner.market.clone(),
            hub: self.inner.hub_id.clone(),
            folders: self.inner.switch_folders().root,
            switches,
        }))
    }

    /// What an agent that starts now is given where `set` is set for the project.
    pub async fn given(
        &self,
        mut set: BTreeMap<String, bool>,
    ) -> Result<BTreeMap<String, bool>, String> {
        let read = self.inner.settings.db.call(move |c| {
            for (name, on) in &mut set {
                *on = *on && !removals::is_marked(c, name)?;
            }
            Ok(set)
        });
        read.await
    }

    /// Makes sure the folders that turn the plugins `off` do so, when the agent uses them.
    async fn check_off(&self, agent: &str, off: Vec<String>) -> Result<(), String> {
        if off.is_empty() {
            return Ok(());
        }
        let driver = self.driver_of(agent).await?;
        if !driver.is_some_and(|driver| driver.get().uses_folders()) {
            return Ok(());
        }
        let folders = self.inner.switch_folders();
        let wrong = blocking(move || {
            let is_wrong = |name: &String| !folders.has_off(name);
            off.into_iter().filter(is_wrong).collect::<Vec<String>>()
        });
        let wrong = wrong.await?;
        if wrong.is_empty() {
            return Ok(());
        }
        let shelf = self.inner.write_shelf().await;
        let folders = self.inner.switch_folders();
        blocking(move || {
            let _shelf = shelf;
            wrong.iter().try_for_each(|name| folders.make_off(name))
        })
        .await?
    }

    pub(super) async fn set_in(
        &self,
        agent: &str,
        project: &str,
    ) -> Result<BTreeMap<String, bool>, String> {
        let agent = agent.to_string();
        let mut set = self
            .inner
            .settings
            .db
            .call(move |c| of_agent(c, &agent))
            .await?;
        Ok(set.remove(project).unwrap_or_default())
    }

    /// Turns the installed plugin `name` on or off in the agent with the id `agent`, for the
    /// project `cwd` belongs to; `None` leaves it as it is everywhere else. Answers everything
    /// set there now. No agent is asked. Poll it on a Tokio worker: it runs git.
    pub async fn set(
        &self,
        agent: &str,
        cwd: &Path,
        name: String,
        on: Option<bool>,
    ) -> Result<BTreeMap<String, bool>, NotSet> {
        let shelf = self.inner.read_shelf().await;
        let store = self.inner.store();
        let there = blocking(move || {
            let _shelf = shelf;
            in_store(&package::installed(&store), &name).map(|there| there.marker.plugin.clone())
        });
        let plugin = there.await.map_err(NotSet::Failed)?;
        let plugin = plugin.ok_or(NotSet::NoPlugin)?;
        let project = self.folders.project_of(cwd).await;
        let project = project.map_err(NotSet::NoProject)?.key;
        let driver = match on {
            Some(_) => self.driver_of(agent).await.map_err(NotSet::Failed)?,
            None => None,
        };
        let change = Change {
            agent: agent.to_string(),
            project,
            plugin,
            on,
            driver: driver.filter(|driver| driver.get().uses_folders()),
        };

        let shelf = self.inner.read_shelf().await;
        let (inner, first) = (self.inner.clone(), change.clone());
        let saved = blocking(move || {
            let _shelf = shelf;
            match first.has_folder(&inner) {
                true => first.save(&inner).map(Some),
                false => Ok(None),
            }
        });
        if let Some(now) = saved.await.map_err(NotSet::Failed)?? {
            return Ok(now);
        }
        let shelf = self.inner.write_shelf().await;
        let inner = self.inner.clone();
        let saved = blocking(move || {
            let _shelf = shelf;
            change.make_folder(&inner)?;
            change.save(&inner)
        });
        saved.await.map_err(NotSet::Failed)?
    }

    /// How the plugins of the agent with the id `agent` are managed; `None` when it is gone, or
    /// of a kind this version does not have.
    async fn driver_of(&self, agent: &str) -> Result<Option<Driver>, String> {
        let db = &self.inner.settings.db;
        let records = db.call(|c| Ok(registry::records(c))).await?;
        let records = records.map_err(|e| e.to_string())?;
        let kind = records.iter().find(|record| record.id == agent);
        let kind = kind.and_then(|record| adapters::find(&record.kind));
        Ok(kind.map(|kind| self.inner.driver(kind)))
    }
}

/// A change of what is set for a project. All of it blocks, and is done with the shelf held.
#[derive(Clone)]
struct Change {
    agent: String,
    /// The project's key.
    project: String,
    plugin: String,
    on: Option<bool>,
    /// The agent's, when it is given folders and the change needs one.
    driver: Option<Driver>,
}

impl Change {
    fn has_folder(&self, inner: &Inner) -> bool {
        let folders = inner.switch_folders();
        match (&self.driver, self.on) {
            (Some(_), Some(true)) => folders.is_current(&self.plugin),
            (Some(_), Some(false)) => folders.has_off(&self.plugin),
            _ => true,
        }
    }

    /// Makes that folder. Only with the shelf written.
    fn make_folder(&self, inner: &Inner) -> Result<(), NotSet> {
        self.check_installed(inner)?;
        let folders = inner.switch_folders();
        match (&self.driver, self.on) {
            _ if self.has_folder(inner) => Ok(()),
            (Some(driver), Some(true)) => match folders.make_on(&self.plugin, driver.get()) {
                // In use by another session: the older one serves until it can be replaced.
                Err(why) if folders.has_on(&self.plugin) => {
                    let line = format!("plugins: {}", mask(&why));
                    inner.settings.log.error(&line);
                    Ok(())
                }
                made => made,
            },
            _ => folders.make_off(&self.plugin),
        }
        .map_err(NotSet::Failed)
    }

    /// Everything set for the project then.
    fn save(&self, inner: &Inner) -> Result<BTreeMap<String, bool>, NotSet> {
        self.check_installed(inner)?;
        let saved = inner.settings.db.call_blocking(|c| {
            set(c, &self.agent, &self.project, &self.plugin, self.on)?;
            of_agent(c, &self.agent)
        });
        let mut now = saved.map_err(NotSet::Failed)?;
        inner.publish(true);
        Ok(now.remove(&self.project).unwrap_or_default())
    }

    /// The shelf was free since the plugin was found: a setting must not outlive its plugin.
    fn check_installed(&self, inner: &Inner) -> Result<(), NotSet> {
        let installed = package::installed(&inner.store());
        in_store(&installed, &self.plugin).ok_or(NotSet::NoPlugin)?;
        let db = &inner.settings.db;
        let read = db.call_blocking(|c| removals::is_marked(c, &self.plugin));
        match read.map_err(NotSet::Failed)? {
            true => Err(NotSet::Removing),
            false => Ok(()),
        }
    }
}

/// Runs `f`, which works on files, on a blocking thread; it goes on when the future is dropped.
pub(super) async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    let done = tokio::task::spawn_blocking(f).await;
    done.map_err(|e| e.to_string())
}

/// What is set in the agent with the id `agent`: each project's plugins by the project's key,
/// and whether each is on.
pub(super) fn of_agent(
    conn: &Connection,
    agent: &str,
) -> rusqlite::Result<BTreeMap<String, BTreeMap<String, bool>>> {
    let mut rows =
        conn.prepare("SELECT project_key, plugin, is_on FROM project_plugins WHERE agent_id = ?1")?;
    let mut found: BTreeMap<String, BTreeMap<String, bool>> = BTreeMap::new();
    for row in rows.query_map([agent], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))? {
        let (project, plugin, on) = row?;
        found.entry(project).or_default().insert(plugin, on);
    }
    Ok(found)
}

pub(super) fn set(
    conn: &Connection,
    agent: &str,
    project: &str,
    plugin: &str,
    on: Option<bool>,
) -> rusqlite::Result<()> {
    match on {
        Some(on) => conn.execute(
            "INSERT INTO project_plugins (agent_id, project_key, plugin, is_on)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT DO UPDATE SET plugin = excluded.plugin, is_on = excluded.is_on",
            params![agent, project, plugin, on],
        ),
        None => conn.execute(
            "DELETE FROM project_plugins
             WHERE agent_id = ?1 AND project_key = ?2 AND plugin = ?3",
            [agent, project, plugin],
        ),
    }?;
    Ok(())
}

pub(super) fn forget(conn: &Connection, plugin: &str) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM project_plugins WHERE plugin = ?1", [plugin])?;
    Ok(())
}

#[cfg(test)]
mod tests;
