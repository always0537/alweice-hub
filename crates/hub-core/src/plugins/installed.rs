//! Installing a marketplace's plugin, switching it in one agent and removing it again: whether a
//! request is taken, and the job that does it.
//!
//! A plugin is installed once it is in the store ([`package`]); an agent that then fails is a
//! switch that is off, and does not undo it. Nothing here writes an agent's files: that is for
//! the drivers ([`super::agents`]).

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use hub_agent::plugins::Marker;
use hub_agent::quota::mask;

use super::agents::{Asked, Change, agents, ask_agents, ask_to_remove, change};
use super::folder::same_name;
use super::inspect::{Found, inspect};
use super::list::{
    Checked, Install, State, content_of, folder_of, in_store, installable, look, rfc3339, state,
};
use super::market::{Entry, Source, read_marketplace};
use super::marketplaces::{self, Row};
use super::package::{self, Installed};
use super::projects;
use super::service::{AgentFailure, Failure, Inner, Plugins, Refused, Run, Task};
use crate::error::ApiError;

impl Plugins {
    /// Starts installing `plugin` of the marketplace with the id `marketplace`; the id of the
    /// job. Poll this on a Tokio worker: it runs the agents' CLIs.
    pub(crate) async fn install(
        &self,
        marketplace: String,
        plugin: String,
    ) -> Result<String, Refused> {
        let shelf = self.0.read_shelf().await;
        let inner = self.0.clone();
        let found = tokio::task::spawn_blocking(move || {
            let _shelf = shelf;
            let Some((row, entry)) = find_entry(&inner, &marketplace, &plugin)? else {
                return Ok(None);
            };
            let checks = inner.settings.db.call_blocking(|c| marketplaces::checks(c));
            let check = checks?
                .remove(&row.id)
                .and_then(|mut checks| checks.remove(&entry.name));
            let content = content_of(&inner, &row, &entry, check.as_ref());
            let installed = package::installed(&inner.store());
            let holder = in_store(&installed, &entry.name).map(|p| p.marker.marketplace.clone());
            Ok::<_, String>(Some((row.id, entry, content, holder)))
        });
        let found = found.await.map_err(|e| Refused::Internal(e.to_string()))?;
        let Some((marketplace, entry, content, holder)) = found.map_err(Refused::Internal)? else {
            return Err(Refused::NotFound);
        };

        let is_own = holder.as_ref() == Some(&marketplace);
        let task = Task::Install {
            marketplace,
            plugin: entry.name.clone(),
            is_far: matches!(entry.source, Source::Git { .. }),
        };
        if let Some(job) = self.unfinished(&task) {
            return Ok(job);
        }
        if is_own {
            return Err(Refused::AlreadyInstalled);
        }
        match installable(&content, holder.is_some()) {
            // What cannot be known before it is downloaded is for the job to say.
            Install::Yes | Install::Unchecked => {}
            Install::SameName => return Err(Refused::SameName),
            _ => return Err(Refused::CantInstall),
        }
        let mcp = content.as_ref().ok().map(|content| &content.mcp);
        let asked = ask_agents(&self.0, None).await;
        let asked = asked.map_err(Refused::Internal)?;
        if !asked.iter().any(|agent| agent.can_take(&entry.name, mcp)) {
            return Err(Refused::NoAgents);
        }
        self.enqueue(task)
    }

    /// Starts turning the installed plugin `name` on or off in the agent with the id `agent`;
    /// the id of the job. Poll this on a Tokio worker: it runs the agent's CLI.
    pub(crate) async fn switch(
        &self,
        name: String,
        agent: String,
        on: bool,
    ) -> Result<String, Refused> {
        // Before anything else is waited for: asking takes a while, and of presses close
        // together the last one has to be the last job.
        let _turn = self.0.turn_of(&agent).lock_owned().await;
        let plugin = self.installed_plugin(name).await?;
        let Marker {
            plugin: name,
            marketplace,
            ..
        } = plugin.marker;
        let asked = ask_agents(&self.0, Some(&agent)).await;
        let Some(asked) = asked.map_err(Refused::Internal)?.pop() else {
            return Err(Refused::NotFound);
        };
        match state(&asked, &name, true, true, Some(&plugin.mcp)) {
            State::Unavailable => {
                return Err(Refused::Unavailable(asked.view.reason.unwrap_or_default()));
            }
            State::OutsideOn | State::OutsideOff => return Err(Refused::Outside),
            State::CantUse if on => return Err(Refused::CantUse),
            _ => {}
        }
        self.enqueue(Task::Switch {
            marketplace,
            plugin: name,
            agent,
            on,
        })
    }

    /// Starts removing the installed plugin `name` from every agent and the store; the id of the
    /// job.
    pub(crate) async fn uninstall(&self, name: String) -> Result<String, Refused> {
        let Marker {
            plugin,
            marketplace,
            ..
        } = self.installed_plugin(name).await?.marker;
        self.enqueue(Task::Remove {
            marketplace,
            plugin,
        })
    }

    /// The plugin `name` as the store has it.
    async fn installed_plugin(&self, name: String) -> Result<Installed, Refused> {
        let shelf = self.0.read_shelf().await;
        let store = self.0.store();
        let found = tokio::task::spawn_blocking(move || {
            let _shelf = shelf;
            in_store(&package::installed(&store), &name).cloned()
        });
        let found = found.await.map_err(|e| Refused::Internal(e.to_string()))?;
        found.ok_or(Refused::NotFound)
    }
}

/// The marketplace with the id `marketplace` and its plugin called `plugin`; `None` when either
/// is not there. Blocks.
fn find_entry(
    inner: &Inner,
    marketplace: &str,
    plugin: &str,
) -> Result<Option<(Row, Entry)>, String> {
    let rows = inner.settings.db.call_blocking(|c| marketplaces::rows(c))?;
    let Some(row) = rows.into_iter().find(|row| row.id == marketplace) else {
        return Ok(None);
    };
    // One that cannot be read offers nothing; the list says why.
    let offered = read_marketplace(&inner.marketplaces().join(&row.id));
    let entry = offered.ok().and_then(|offered| {
        let mut plugins = offered.plugins.into_iter();
        plugins.find(|entry| same_name(&entry.name, plugin))
    });
    Ok(entry.map(|entry| (row, entry)))
}

/// A plugin whose files are on this machine.
struct Ready {
    dir: PathBuf,
    found: Arc<Found>,
    /// Of the repository the files are in.
    commit: String,
}

/// The job that installs `plugin` of the marketplace with the id `marketplace`.
pub(super) async fn install(run: &Run, marketplace: &str, plugin: &str) -> Result<(), Failure> {
    let inner = &run.inner;
    let shelf = inner.read_shelf().await;
    let reader = inner.clone();
    let (marketplace, plugin) = (marketplace.to_string(), plugin.to_string());
    let wanted = inner.blocking(move || {
        let _shelf = shelf;
        look_up(&reader, &marketplace, &plugin)
    });
    let Some((row, entry, ready)) = wanted.await?? else {
        return Ok(());
    };
    let ready = match ready {
        Some(ready) => ready,
        None => download(run, &row, &entry).await?,
    };
    let name = entry.name.clone();
    if !ready.found.can_install() {
        return Err(ApiError::cant_install_plugin().into());
    }

    let asked = ask_agents(inner, None).await;
    let asked = asked.map_err(|e| inner.internal(e))?;
    let takers: Vec<&Asked> = asked
        .iter()
        .filter(|agent| agent.can_take(&name, Some(&ready.found.mcp)))
        .collect();
    if takers.is_empty() {
        return Err(ApiError::no_agents_for_plugin().into());
    }

    let shelf = inner.write_shelf().await;
    let packer = inner.clone();
    let packed = inner.blocking(move || {
        let _shelf = shelf;
        // What an earlier plugin of this name left: every project starts with the default.
        let db = &packer.settings.db;
        db.call_blocking(|c| projects::forget(c, &entry.name))
            .map_err(|e| packer.internal(e))?;
        pack(&packer, row, &entry, ready).map_err(|why| because(&why))?;
        // The plugin is installed all the same: they are made again when they are needed.
        let made = packer.folder_driver().and_then(|driver| match driver {
            Some(driver) => packer.switch_folders().make(&entry.name, driver.get()),
            None => Ok(()),
        });
        if let Err(why) = made {
            packer
                .settings
                .log
                .error(&format!("plugins: {}", mask(&why)));
        }
        Ok::<_, Failure>(())
    });
    packed.await??;

    // Packing has just written the store's index, which the agents read.
    let mut failures = Vec::new();
    for agent in takers {
        if let Err(message) = change(inner, agent, &name, Change::Install).await {
            failures.push(failure(agent, message));
        }
    }
    Failure::in_agents(failures)
}

/// The job that turns the installed plugin `plugin` on or off in the agent with the id `agent`.
pub(super) async fn switch(
    run: &Run,
    marketplace: &str,
    plugin: &str,
    agent: &str,
    on: bool,
) -> Result<(), Failure> {
    let inner = &run.inner;
    // What is gone since the job was asked for is as good as off.
    let gone = |what: &str| match on {
        true => Err(because(what)),
        false => Ok(()),
    };
    if !is_installed(inner, marketplace, plugin).await? {
        return gone(&format!("{plugin} is not installed any more."));
    }
    let found = agents(inner, Some(agent)).await;
    let Some(agent) = found.map_err(|e| inner.internal(e))?.pop() else {
        return gone("This agent is not in the Hub any more.");
    };
    if on {
        let shelf = inner.write_shelf().await;
        let (store, market) = (inner.store(), inner.market.clone());
        let rebuilt = inner.blocking(move || {
            let _shelf = shelf;
            package::rebuild_index(&store, &market)
        });
        rebuilt.await?.map_err(|why| because(&why))?;
    }
    let to = if on { Change::On } else { Change::Off };
    let changed = change(inner, &agent, plugin, to).await;
    let failed = changed.err().map(|message| failure(&agent, message));
    Failure::in_agents(failed.into_iter().collect())
}

/// The job that removes the installed plugin `plugin`. It leaves the store last, once no agent
/// has it: some read it there. After a failure the user can try again.
pub(super) async fn remove(run: &Run, marketplace: &str, plugin: &str) -> Result<(), Failure> {
    let inner = &run.inner;
    if !is_installed(inner, marketplace, plugin).await? {
        return Ok(());
    }
    if inner.settings.agent_env.is_none() {
        return Err(because("The agents cannot be found without a home folder."));
    }
    let asked = ask_to_remove(inner).await;
    let mut failures = Vec::new();
    for agent in asked.map_err(|e| inner.internal(e))? {
        let removed = match &agent.view.error {
            Some(message) => Err(message.clone()),
            // Nobody can ask one of a kind this version does not have.
            None if agent.driver.is_some() && agent.plugin(plugin, true).is_none() => Ok(()),
            None => change(inner, &agent, plugin, Change::Remove).await,
        };
        if let Err(message) = removed {
            failures.push(failure(&agent, message));
        }
    }
    Failure::in_agents(failures)?;

    let shelf = inner.write_shelf().await;
    let remover = inner.clone();
    let (plugin, changed) = (plugin.to_string(), run.changed.clone());
    let unpacked = inner.blocking(move || {
        let _shelf = shelf;
        package::unpackage(&remover.store(), &remover.market, &plugin)?;
        changed.store(true, Ordering::SeqCst);
        // The plugin is gone all the same; installing one of this name forgets them again.
        let db = &remover.settings.db;
        if let Err(e) = db.call_blocking(|c| projects::forget(c, &plugin)) {
            let line = format!("Couldn't forget the projects' settings of {plugin}: {e}");
            remover.settings.log.error(&line);
        }
        remover.switch_folders().remove(&plugin);
        Ok::<_, String>(())
    });
    unpacked.await?.map_err(|why| because(&why))
}

/// Whether the store has `plugin` from the marketplace with the id `marketplace`.
async fn is_installed(inner: &Inner, marketplace: &str, plugin: &str) -> Result<bool, Failure> {
    let shelf = inner.read_shelf().await;
    let store = inner.store();
    let installed = inner.blocking(move || {
        let _shelf = shelf;
        package::installed(&store)
    });
    let installed = installed.await?;
    let there = in_store(&installed, plugin);
    Ok(there.is_some_and(|there| there.marker.marketplace == marketplace))
}

fn failure(agent: &Asked, message: String) -> AgentFailure {
    AgentFailure {
        agent: agent.view.id.clone(),
        name: agent.view.name.clone(),
        message,
    }
}

/// `INTERNAL` with a reason the user can do something about.
fn because(why: &str) -> Failure {
    Failure::new("INTERNAL", why)
}

/// What a job is to install, with its files unless they have to be downloaded first; `None` when
/// it has been installed since the job was asked for.
type Wanted = Option<(Row, Entry, Option<Ready>)>;

/// Blocks.
fn look_up(inner: &Inner, marketplace: &str, plugin: &str) -> Result<Wanted, Failure> {
    let found = find_entry(inner, marketplace, plugin).map_err(|e| inner.internal(e))?;
    let Some((row, entry)) = found else {
        return Err(because(&format!("{plugin} is not in its marketplace.")));
    };
    match in_store(&package::installed(&inner.store()), &entry.name) {
        Some(there) if there.marker.marketplace == row.id => return Ok(None),
        Some(_) => return Err(ApiError::plugin_same_name().into()),
        None => {}
    }
    let ready = match &entry.source {
        Source::Unsupported => return Err(ApiError::cant_install_plugin().into()),
        Source::Git { .. } => None,
        Source::Path(path) => {
            let dir = folder_of(&inner.marketplaces().join(&row.id), path);
            let found = look(inner, &row, &dir, &entry).map_err(|why| because(&why))?;
            let commit = row.commit.clone();
            Some(Ready { dir, found, commit })
        }
    };
    Ok(Some((row, entry, ready)))
}

/// Downloads the plugin `entry` from the repository it is in, and keeps what was found in it for
/// the list, also when it cannot be installed.
async fn download(run: &Run, row: &Row, entry: &Entry) -> Result<Ready, Failure> {
    let inner = &run.inner;
    let Source::Git { url, path, rev } = &entry.source else {
        return Err(ApiError::cant_install_plugin().into());
    };
    let repo = run.work.join("repo");
    let commit = marketplaces::download(run, url, rev.as_ref(), &repo).await?;
    let dir = folder_of(&repo, path.as_deref().unwrap_or_default());

    let (db, id, at) = (
        inner.settings.db.clone(),
        row.id.clone(),
        row.commit.clone(),
    );
    let (there, entry, at_commit) = (dir.clone(), entry.clone(), commit.clone());
    let looked = inner.blocking(move || {
        let found = match inspect(&there, &entry) {
            Ok(found) => found,
            Err(why) => return Ok(Err(why)),
        };
        let check = Checked::new(&there, &entry, &entry.name, &found, at_commit);
        db.call_blocking(|c| marketplaces::keep_check(c, &id, &entry.name, &at, &check))?;
        Ok::<_, String>(Ok(found))
    });
    let found = looked.await?.map_err(|e| inner.internal(e))?;
    let found = Arc::new(found.map_err(|why| because(&why))?);
    if found.can_install() {
        run.installing();
    }
    Ok(Ready { dir, found, commit })
}

/// Blocks.
fn pack(inner: &Inner, row: Row, entry: &Entry, ready: Ready) -> Result<(), String> {
    let origin = Marker {
        plugin: entry.name.clone(),
        marketplace: row.id,
        marketplace_name: row.name,
        commit: ready.commit,
        packed_at: rfc3339(inner.settings.clock.now()),
        hub: inner.hub_id.clone(),
        content: None,
    };
    package::package(
        &ready.dir,
        entry,
        &ready.found,
        &inner.store(),
        &inner.market,
        &origin,
    )
}
