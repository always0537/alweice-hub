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
use super::inspect::Found;
use super::list::{Install, content_of, folder_of, in_store, installable, look, rfc3339};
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
        };
        if let Some(job) = self.unfinished(&task) {
            return Ok(job);
        }
        if is_own {
            return Err(Refused::AlreadyInstalled);
        }
        match installable(&content, holder.is_some()) {
            Install::Yes => {}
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
    row: Row,
    entry: Entry,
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
    let ready = inner.blocking(move || {
        let _shelf = shelf;
        prepare(&reader, &marketplace, &plugin)
    });
    let Some(ready) = ready.await?? else {
        return Ok(());
    };
    let name = ready.entry.name.clone();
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
        pack(&packer, ready)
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

/// `None` when the plugin has been installed since the job was asked for. Blocks.
fn prepare(inner: &Inner, marketplace: &str, plugin: &str) -> Result<Option<Ready>, Failure> {
    let found = find_entry(inner, marketplace, plugin).map_err(|e| inner.internal(e))?;
    let Some((row, entry)) = found else {
        return Err(because(&format!("{plugin} is not in its marketplace.")));
    };
    match in_store(&package::installed(&inner.store()), &entry.name) {
        Some(there) if there.marker.marketplace == row.id => return Ok(None),
        Some(_) => return Err(ApiError::plugin_same_name().into()),
        None => {}
    }
    let Source::Path(path) = &entry.source else {
        return Err(ApiError::cant_install_plugin().into());
    };
    let dir = folder_of(&inner.marketplaces().join(&row.id), path);
    let found = look(inner, &row, &dir, &entry).map_err(|why| because(&why))?;
    Ok(Some(Ready {
        commit: row.commit.clone(),
        row,
        entry,
        dir,
        found,
    }))
}

/// Blocks.
fn pack(inner: &Inner, ready: Ready) -> Result<(), String> {
    let origin = Marker {
        plugin: ready.entry.name.clone(),
        marketplace: ready.row.id,
        marketplace_name: ready.row.name,
        commit: ready.commit,
        packed_at: rfc3339(inner.settings.clock.now()),
        hub: inner.hub_id.clone(),
    };
    package::package(
        &ready.dir,
        &ready.entry,
        &ready.found,
        &inner.store(),
        &inner.market,
        &origin,
    )
}
