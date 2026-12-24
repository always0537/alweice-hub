//! Installing a marketplace's plugin: whether a request is taken, and the job that does it.
//!
//! A plugin is installed once it is in the store ([`package`]); an agent that then fails is a
//! switch that is off, and does not undo it. Nothing here writes an agent's files: that is for
//! the drivers ([`super::agents`]).

use std::path::PathBuf;
use std::sync::Arc;

use hub_agent::plugins::Marker;

use super::agents::{self, Asked, ask_agents};
use super::folder::same_name;
use super::inspect::{Found, inspect};
use super::list::{Checked, Install, content_of, folder_of, in_store, installable, look, rfc3339};
use super::market::{Entry, Source, read_marketplace};
use super::marketplaces::{self, Row};
use super::package;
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
            let content = content_of(&inner, &row, &entry, check);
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
        let agents = ask_agents(&self.0).await.map_err(Refused::Internal)?;
        if !agents.iter().any(|agent| agent.can_take(&entry.name, mcp)) {
            return Err(Refused::NoAgents);
        }
        self.enqueue(task)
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

    let agents = ask_agents(inner).await.map_err(|e| inner.internal(e))?;
    let takers: Vec<&Asked> = agents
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
        pack(&packer, row, &entry, ready)
    });
    packed.await?.map_err(|why| because(&why))?;

    // Packing has just written the store's index, which the agents read.
    let mut failures = Vec::new();
    for agent in takers {
        if let Err(message) = agents::install(inner, agent, &name).await {
            failures.push(AgentFailure {
                agent: agent.view.id.clone(),
                name: agent.view.name.clone(),
                message,
            });
        }
    }
    Failure::in_agents(failures)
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
    let (there, entry) = (dir.clone(), entry.clone());
    let looked = inner.blocking(move || {
        let found = match inspect(&there, &entry) {
            Ok(found) => found,
            Err(why) => return Ok(Err(why)),
        };
        let check = Checked::from(&found);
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
