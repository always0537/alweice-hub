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

use super::service::{Driver, Inner, Plugins};
use crate::folders::Folders;

/// What is set for each project, and what an agent is given of it. A clone is the same one.
#[derive(Clone)]
pub(crate) struct ProjectPlugins {
    inner: Arc<Inner>,
    folders: Arc<Folders>,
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
    /// whatever the store holds. `Err` is why the agent must not start: it would have a plugin
    /// the user turned off. Poll it on a Tokio worker: it runs git.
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

/// Runs `f`, which works on files, on a blocking thread; it goes on when the future is dropped.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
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

/// Turns `plugin` on or off for a project; `None` forgets what was set.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "used once a project's plugins can be changed")
)]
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

/// Removes what every project has set for `plugin`.
pub(super) fn forget(conn: &Connection, plugin: &str) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM project_plugins WHERE plugin = ?1", [plugin])?;
    Ok(())
}

#[cfg(test)]
mod tests;
