//! The plugins turned on and off for one project in every agent of a kind (PRD-54), kept in the
//! `project_switches` table. An agent the Hub starts is given them then, and [`super::project_sync`]
//! writes them to the project's files too, for one that is started elsewhere (ADR-64-1).

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use hub_agent_base::plugins::ProjectProblem;
use hub_agent_base::quota::mask;
use hub_agent_base::session::PluginSwitches;
use hub_folders::Folders;
use rusqlite::{Connection, OptionalExtension, params};

use super::list::in_store;
use super::package;
use super::project_sync::Codes;
use super::removals;
use super::service::{Driver, Inner, Plugins};

/// What is set for each project, and what an agent is given of it. A clone is the same one.
#[derive(Clone)]
pub struct ProjectPlugins {
    pub(super) inner: Arc<Inner>,
    pub(super) folders: Arc<Folders>,
}

pub(crate) enum NotSet {
    /// There is no such plugin, project or kind of agent here.
    NotFound,
    /// The plugin is being removed.
    Removing,
    /// Why nobody can tell which project it is.
    NoProject(String),
    Failed(String),
}

impl ProjectPlugins {
    /// Lets `plugins` know the projects too.
    pub(crate) fn new(plugins: &Plugins, folders: Arc<Folders>) -> ProjectPlugins {
        let _ = plugins.0.folders.set(folders.clone());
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
            .call(move |c| match kind_of(c, &id)? {
                Some(kind) => of_kind(c, &kind),
                None => Ok(BTreeMap::new()),
            })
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
    pub(crate) async fn given(&self, mut set: Switches) -> Result<Switches, String> {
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

    pub(super) async fn set_in(&self, kind: &str, project: &str) -> Result<Switches, String> {
        let kind = kind.to_string();
        let mut set = self
            .inner
            .settings
            .db
            .call(move |c| of_kind(c, &kind))
            .await?;
        Ok(set.remove(project).unwrap_or_default())
    }

    /// Turns the installed plugin `name` on or off in the agents of the kind of the one with the id
    /// `agent`, for the project `cwd` belongs to; `None` leaves it as it is everywhere else. Answers
    /// everything set there now. No agent is asked. Poll it on a Tokio worker: it runs git.
    pub(crate) async fn set(
        &self,
        agent: &str,
        cwd: &Path,
        name: String,
        on: Option<bool>,
    ) -> Result<Switches, NotSet> {
        let plugin = self.installed(name).await?;
        let project = self.folders.project_of(cwd).await;
        let project = project.map_err(NotSet::NoProject)?.key;
        let id = agent.to_string();
        let kind = self.inner.settings.db.call(move |c| kind_of(c, &id)).await;
        let kind = kind.map_err(NotSet::Failed)?;
        let kind = kind.ok_or_else(|| NotSet::Failed("the agent was removed".to_string()))?;
        let driver = self
            .inner
            .settings
            .kinds
            .find(&kind)
            .map(|kind| self.inner.driver(kind));
        let (of, key) = (kind.clone(), project.clone());
        let change = Change {
            kind,
            project,
            plugin,
            on,
            driver: driver.filter(|driver| on.is_some() && driver.get().uses_folders()),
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
        let now = match saved.await.map_err(NotSet::Failed)?? {
            Some(now) => now,
            None => self.make_and_save(change).await?,
        };
        // What is wrong with the files is told with the project.
        self.write_set(&of, &key).await;
        Ok(now)
    }

    /// [`ProjectPlugins::set`] for the agents of `kind` in the project with the key `project`, which
    /// has to have sessions here: what is wrong with its files then.
    pub(crate) async fn set_listed(
        &self,
        project: String,
        kind: String,
        name: String,
        on: Option<bool>,
    ) -> Result<Codes, NotSet> {
        let is_listed = self.folders.projects().iter().any(|p| p.key == project);
        let records = self.records().await.map_err(NotSet::Failed)?;
        let has_agent = records.iter().any(|record| record.kind == kind);
        if !is_listed || !has_agent || self.inner.settings.kinds.find(&kind).is_none() {
            return Err(NotSet::NotFound);
        }
        let plugin = self.installed(name).await?;
        let (of, key) = (kind.clone(), project.clone());
        let change = Change {
            kind,
            project,
            plugin,
            on,
            // It is set whether or not the folder can be made: that is a problem of the files.
            driver: None,
        };
        let shelf = self.inner.read_shelf().await;
        let inner = self.inner.clone();
        let saved = blocking(move || {
            let _shelf = shelf;
            change.save(&inner)
        });
        saved.await.map_err(NotSet::Failed)??;
        Ok(self.write_set(&of, &key).await)
    }

    /// Keeps `on` for the installed plugin `plugin` in the agents of `kind`, and what was set
    /// before. The files are the caller's to write.
    pub(super) async fn replace(
        &self,
        kind: &str,
        project: &str,
        plugin: &str,
        on: Option<bool>,
    ) -> Result<Option<bool>, String> {
        let [kind, project, plugin] = [kind, project, plugin].map(str::to_string);
        let db = &self.inner.settings.db;
        db.call(move |c| {
            let tx = c.transaction()?;
            let there = of_kind(&tx, &kind)?.remove(&project).unwrap_or_default();
            set(&tx, &kind, &project, &plugin, on)?;
            tx.commit()?;
            Ok(there.get(&plugin).copied())
        })
        .await
    }

    /// Writes what was just set to the project's files, and tells every open page. It is set all the
    /// same when that does not work: what is wrong.
    async fn write_set(&self, kind: &str, project: &str) -> Codes {
        let written = self.write_files(kind, project).await;
        self.inner.publish(true);
        written.unwrap_or_else(|e| {
            self.inner.internal(e);
            vec![ProjectProblem::failed("").code()]
        })
    }

    /// The installed plugin `name`, in any case, as the store spells it.
    async fn installed(&self, name: String) -> Result<String, NotSet> {
        let shelf = self.inner.read_shelf().await;
        let store = self.inner.store();
        let there = blocking(move || {
            let _shelf = shelf;
            in_store(&package::installed(&store), &name).map(|there| there.marker.plugin.clone())
        });
        let there = there.await.map_err(NotSet::Failed)?;
        there.ok_or(NotSet::NotFound)
    }

    async fn make_and_save(&self, change: Change) -> Result<Switches, NotSet> {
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
        let id = agent.to_string();
        let kind = self.inner.settings.db.call(move |c| kind_of(c, &id));
        let kind = kind
            .await?
            .and_then(|kind| self.inner.settings.kinds.find(&kind));
        Ok(kind.map(|kind| self.inner.driver(kind)))
    }
}

/// A change of what is set for a project. All of it blocks, and is done with the shelf held.
#[derive(Clone)]
struct Change {
    /// The kind of agent.
    kind: String,
    /// The project's key.
    project: String,
    plugin: String,
    on: Option<bool>,
    /// The kind's, when it is given folders and the change needs one.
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
    fn save(&self, inner: &Inner) -> Result<Switches, NotSet> {
        self.check_installed(inner)?;
        let saved = inner.settings.db.call_blocking(|c| {
            set(c, &self.kind, &self.project, &self.plugin, self.on)?;
            of_kind(c, &self.kind)
        });
        let mut now = saved.map_err(NotSet::Failed)?;
        Ok(now.remove(&self.project).unwrap_or_default())
    }

    /// The shelf was free since the plugin was found: a setting must not outlive its plugin.
    fn check_installed(&self, inner: &Inner) -> Result<(), NotSet> {
        let installed = package::installed(&inner.store());
        in_store(&installed, &self.plugin).ok_or(NotSet::NotFound)?;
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

/// The kind of the agent with the id `agent`; `None` when it is gone.
fn kind_of(conn: &Connection, agent: &str) -> rusqlite::Result<Option<String>> {
    let sql = "SELECT kind FROM agents WHERE id = ?1";
    conn.query_row(sql, [agent], |r| r.get(0)).optional()
}

/// What is set in the agents of `kind`: each project's plugins by the project's key, and whether
/// each is on.
pub(super) fn of_kind(
    conn: &Connection,
    kind: &str,
) -> rusqlite::Result<BTreeMap<String, Switches>> {
    let mut rows =
        conn.prepare("SELECT project_key, plugin, is_on FROM project_switches WHERE kind = ?1")?;
    let mut found: BTreeMap<String, Switches> = BTreeMap::new();
    for row in rows.query_map([kind], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))? {
        let (project, plugin, on) = row?;
        found.entry(project).or_default().insert(plugin, on);
    }
    Ok(found)
}

/// Each plugin that is set, and whether it is on.
pub(super) type Switches = BTreeMap<String, bool>;

/// What is set, by the project's key and the kind of agent.
pub(super) fn all(
    conn: &Connection,
) -> rusqlite::Result<BTreeMap<String, BTreeMap<String, Switches>>> {
    let mut rows = conn.prepare("SELECT project_key, kind, plugin, is_on FROM project_switches")?;
    let mut found: BTreeMap<String, BTreeMap<String, Switches>> = BTreeMap::new();
    for row in rows.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))? {
        let (project, kind, plugin, on) = row?;
        let kinds = found.entry(project).or_default();
        kinds.entry(kind).or_default().insert(plugin, on);
    }
    Ok(found)
}

/// Writes none for a kind whose last agent was removed meanwhile.
pub(super) fn set(
    conn: &Connection,
    kind: &str,
    project: &str,
    plugin: &str,
    on: Option<bool>,
) -> rusqlite::Result<()> {
    match on {
        Some(on) => conn.execute(
            "INSERT INTO project_switches (kind, project_key, plugin, is_on)
             SELECT ?1, ?2, ?3, ?4 WHERE EXISTS (SELECT 1 FROM agents WHERE kind = ?1)
             ON CONFLICT (kind, project_key, plugin)
             DO UPDATE SET plugin = excluded.plugin, is_on = excluded.is_on",
            params![kind, project, plugin, on],
        ),
        None => conn.execute(
            "DELETE FROM project_switches
             WHERE kind = ?1 AND project_key = ?2 AND plugin = ?3",
            [kind, project, plugin],
        ),
    }?;
    Ok(())
}

pub(super) fn forget(conn: &Connection, plugin: &str) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM project_switches WHERE plugin = ?1", [plugin])?;
    Ok(())
}

#[cfg(test)]
mod tests;
