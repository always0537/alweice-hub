//! agy's plugins, with `agy plugin ...` (as of agy 1.6.4). It goes by name alone and has no
//! marketplaces: a plugin is installed from its folder, over whatever has its name, and copied.
//! It lists every plugin's `source` as `claude-code`, so the Hub's are told by the marker file
//! that was copied with them.
//!
//! Turning a plugin off uninstalls it; turning it on installs it again.
//!
//! For one project agy has no switches, but it reads `.agents/` in every folder a session is
//! given: `.agents/plugins/<name>/` is a plugin to load, as `agy plugin install` leaves it, and
//! `exclude` in `.agents/plugins.json` names the plugins not to load (ADR-54-2).

use std::collections::{BTreeMap, BTreeSet};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Map, Value, json};
use tokio::process::Command;

use super::Agy;
use crate::AgentKind;
use crate::adapters::plugins::{
    At, Driver, PluginCli, Ran, known_to_load, listed, reading, run_cli,
};
use crate::plugins::{Found, MARKER_FILE, Marker, PluginError};
use crate::session::PluginSwitches;

#[cfg(test)]
mod tests;

pub(super) static AGY_PLUGINS: Driver<AgyPlugins> = Driver(AgyPlugins);

pub(super) struct AgyPlugins;

/// agy puts the plugin's folder in place of this when it installs one.
const PLUGIN_ROOT: &str = "${CLAUDE_PLUGIN_ROOT}/";

const MANIFEST: &str = ".claude-plugin/plugin.json";
const MCP_FILE: &str = ".mcp.json";

/// The most read of a project's `.agents/plugins.json`.
const MAX_PROJECT_FILE: u64 = 1024 * 1024;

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
                let packed = Marker::read(&plugin.path);
                let ours = packed.as_ref().is_some_and(|marker| marker.hub == id);
                Found {
                    name: plugin.name,
                    marketplace: ours.then(|| market.clone()),
                    version: plugin.version,
                    enabled: plugin.enabled,
                    ours,
                    from_other_hub: packed.is_some() && !ours,
                    packed,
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

    fn uses_folders(&self) -> bool {
        true
    }

    /// Writes what `agy plugin install` (1.6.4) makes of a plugin for Claude Code.
    fn convert(&self, dir: &Path, final_dir: &Path) -> Result<(), PluginError> {
        let manifest = read_object(dir, MANIFEST)?
            .ok_or_else(|| PluginError::new(&format!("{MANIFEST} does not exist")))?;
        let kept: Map<String, Value> = manifest
            .into_iter()
            .filter(|(key, _)| ["name", "version", "description"].contains(&key.as_str()))
            .collect();
        write_json(dir, "plugin.json", &Value::Object(kept))?;

        let Some(mut mcp) = read_object(dir, MCP_FILE)? else {
            return Ok(());
        };
        let Some(Value::Object(mut servers)) = mcp.remove("mcpServers") else {
            return Err(PluginError::new(&format!("{MCP_FILE} has no mcpServers")));
        };
        let root = final_dir.to_string_lossy();
        for server in servers.values_mut() {
            if let Some(server) = server.as_object_mut() {
                server.remove("type");
                if let Some(url) = server.remove("url") {
                    server.insert("serverUrl".to_string(), url);
                }
            }
            fill_in_root(server, &root);
        }
        write_json(dir, "mcp_config.json", &json!({"mcpServers": servers}))
    }

    fn excluded(&self, cwd: &Path, top: &Path) -> Vec<String> {
        let top = if cwd.starts_with(top) { top } else { cwd };
        let names: BTreeSet<String> = cwd
            .ancestors()
            .take_while(|dir| dir.starts_with(top))
            .flat_map(excluded_in)
            .collect();
        names.into_iter().collect()
    }
}

/// The folders a session is given so that `plugins` are on and off in it. `takes_folders`:
/// whether this agy takes any. A plugin that cannot be turned on is left out; one that cannot
/// be turned off is an error saying why, as the user would go on with a plugin they turned off.
/// Blocks: call it in `spawn_blocking`.
pub(super) fn switched_folders(
    home: &Path,
    plugins: &PluginSwitches,
    takes_folders: bool,
) -> Result<Vec<PathBuf>, String> {
    let mut folders = Vec::new();
    for (name, on) in &plugins.switches {
        // agy goes by name alone: either folder would change the user's own plugin.
        if is_someone_elses(home, name, &plugins.hub) {
            continue;
        }
        let folder = plugins
            .folders
            .join(if *on { "on" } else { "off" })
            .join(name);
        let ready = if *on {
            folder.is_dir()
        } else {
            project_file(&folder).is_file()
        };
        if takes_folders && ready {
            folders.push(folder);
        } else if !*on {
            let why = if takes_folders {
                "the Hub's folder for it is missing"
            } else {
                "this version of Antigravity CLI can't switch plugins for one project"
            };
            return Err(format!("{name} can't be turned off: {why}"));
        }
    }
    Ok(folders)
}

/// Whether the plugin `name` installed for the user is surely not from the Hub `hub`: it has no
/// marker, or another Hub's. One whose marker cannot be read counts as the Hub's, so that
/// turning it off is not skipped.
fn is_someone_elses(home: &Path, name: &str, hub: &str) -> bool {
    let dir = Agy.default_dir(home).join("config/plugins").join(name);
    if !dir.is_dir() {
        return false;
    }
    match std::fs::read(dir.join(MARKER_FILE)) {
        Ok(bytes) => serde_json::from_slice::<Marker>(&bytes).is_ok_and(|marker| marker.hub != hub),
        Err(e) => e.kind() == ErrorKind::NotFound,
    }
}

/// Where agy reads which plugins the folder `dir` turns off.
fn project_file(dir: &Path) -> PathBuf {
    dir.join(".agents").join("plugins.json")
}

/// The JSON object in the plugin's file `rel`; `None` when there is no such file.
fn read_object(dir: &Path, rel: &str) -> Result<Option<Map<String, Value>>, PluginError> {
    let bytes = match std::fs::read(dir.join(rel)) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(PluginError::new(&format!("cannot read {rel}: {e}"))),
    };
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|e| PluginError::new(&format!("cannot read {rel}: {e}")))
}

fn write_json(dir: &Path, rel: &str, value: &Value) -> Result<(), PluginError> {
    std::fs::write(dir.join(rel), format!("{value:#}\n"))
        .map_err(|e| PluginError::new(&format!("cannot write {rel}: {e}")))
}

/// Puts `root` in place of `${CLAUDE_PLUGIN_ROOT}` in every string in `value`. What follows it
/// stays as it is, so a path on Windows can have both `\` and `/`, as agy's own do.
fn fill_in_root(value: &mut Value, root: &str) {
    match value {
        Value::String(text) => *text = text.replace(PLUGIN_ROOT.trim_end_matches('/'), root),
        Value::Array(all) => all.iter_mut().for_each(|v| fill_in_root(v, root)),
        Value::Object(all) => all.values_mut().for_each(|v| fill_in_root(v, root)),
        _ => {}
    }
}

/// The names in `exclude` of `.agents/plugins.json` in `dir`. Whoever wrote the project wrote
/// that file, so nothing but a plain file of a sensible size is read.
fn excluded_in(dir: &Path) -> Vec<String> {
    let read = || {
        let path = project_file(dir);
        // Before opening it: opening a FIFO waits for a writer.
        if !std::fs::symlink_metadata(&path).ok()?.is_file() {
            return None;
        }
        let mut bytes = Vec::new();
        let file = std::fs::File::open(&path).ok()?;
        file.take(MAX_PROJECT_FILE + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes.len() as u64 > MAX_PROJECT_FILE {
            return None;
        }
        let json: Value = serde_json::from_slice(&bytes).ok()?;
        let names = json.get("exclude")?.as_array()?.iter();
        Some(
            names
                .filter_map(|n| n.as_str().map(str::to_string))
                .collect(),
        )
    };
    read().unwrap_or_default()
}
