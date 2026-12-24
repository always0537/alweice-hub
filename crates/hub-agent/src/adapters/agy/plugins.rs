//! agy's plugins, with `agy plugin ...` (as of agy 1.6.4). It goes by name alone and has no
//! marketplaces: a plugin is installed from its folder, over whatever has its name, and copied.
//! It lists every plugin's `source` as `claude-code`, so the Hub's are told by the marker file
//! that was copied with them.
//!
//! Turning a plugin off uninstalls it; turning it on installs it again.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;
use tokio::process::Command;

use super::Agy;
use crate::AgentKind;
use crate::adapters::plugins::{
    At, Driver, PluginCli, Ran, known_to_load, listed, reading, run_cli,
};
use crate::plugins::{Found, Marker, PluginError};

#[cfg(test)]
mod tests;

pub(super) static AGY_PLUGINS: Driver<AgyPlugins> = Driver(AgyPlugins);

pub(super) struct AgyPlugins;

/// agy puts the plugin's folder in place of this when it installs one.
const PLUGIN_ROOT: &str = "${CLAUDE_PLUGIN_ROOT}/";

/// A plugin in `agy plugin list --json`.
#[derive(Deserialize)]
struct Listed {
    name: String,
    enabled: bool,
    version: Option<String>,
    path: PathBuf,
}

#[async_trait::async_trait]
impl PluginCli for AgyPlugins {
    fn kind(&self) -> &'static dyn AgentKind {
        &Agy
    }

    fn one_per_name(&self) -> bool {
        true
    }

    fn set_env(&self, cmd: &mut Command, _dir: Option<&Path>) {
        cmd.env("AGY_CLI_DISABLE_AUTO_UPDATE", "true");
    }

    fn usable(&self, mcp: &BTreeMap<String, Value>) -> bool {
        mcp.values()
            .all(|server| known_to_load(server, Some(PLUGIN_ROOT)))
    }

    async fn list(&self, at: At<'_>) -> Result<Vec<Found>, PluginError> {
        let (command, run) = run_cli(self, at, &["plugin", "list"], &["--json".as_ref()]).await?;
        let all: Vec<Listed> = listed(&command, &run)?;
        let (id, market) = (at.hub.id.to_string(), at.hub.market.to_string());
        reading(move || {
            let found = all.into_iter().map(|plugin| {
                let ours = Marker::read(&plugin.path).is_some_and(|marker| marker.hub == id);
                Found {
                    name: plugin.name,
                    marketplace: ours.then(|| market.clone()),
                    version: plugin.version,
                    enabled: plugin.enabled,
                    ours,
                    error: None,
                }
            });
            Ok(found.collect())
        })
        .await
    }

    async fn add_store(&self, _at: At<'_>) -> Result<(), PluginError> {
        Ok(())
    }

    async fn install(&self, at: At<'_>, name: &str) -> Result<Ran, PluginError> {
        let folder = at.hub.store.join("plugins").join(name);
        let (command, run) =
            run_cli(self, at, &["plugin", "install"], &[folder.as_os_str()]).await?;
        Ok(Ran::new(command, &run))
    }

    async fn enable(&self, at: At<'_>, name: &str) -> Result<Ran, PluginError> {
        let (command, run) = run_cli(self, at, &["plugin", "enable"], &[name.as_ref()]).await?;
        Ok(Ran::new(command, &run))
    }

    async fn disable(&self, at: At<'_>, name: &str) -> Result<Ran, PluginError> {
        self.uninstall(at, name).await
    }

    async fn uninstall(&self, at: At<'_>, name: &str) -> Result<Ran, PluginError> {
        let (command, run) = run_cli(self, at, &["plugin", "uninstall"], &[name.as_ref()]).await?;
        Ok(Ran::new(command, &run))
    }
}
