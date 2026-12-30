//! agy 1.6.4 knows a plugin by its name alone: an install copies the folder over whatever has
//! that name, and every `source` is listed as `claude-code`. It has no switches for a project,
//! but reads `.agents/plugins/<name>/` and `exclude` in `.agents/plugins.json` in every folder
//! a session is given.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

use hub_agent_base::AgentKind;
use hub_agent_base::adapters::plugins::{
    At, Driver, PluginCli, Ran, known_to_load, listed, reading, run_cli,
};
use hub_agent_base::plugins::{
    Found, MARKER_FILE, Marker, NotWritten, Plan, PluginError, ProjectAt, ProjectCopy,
    ProjectProblem, Written,
};
use hub_agent_base::session::{AgentCtx, PluginSwitches};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use tokio::process::Command;

use super::Agy;

mod project;
#[cfg(test)]
mod tests;

pub(super) static AGY_PLUGINS: Driver<AgyPlugins> = Driver(AgyPlugins);

pub(super) struct AgyPlugins;

/// agy puts the plugin's folder in place of this when it installs one.
const PLUGIN_ROOT: &str = "${CLAUDE_PLUGIN_ROOT}/";

const MANIFEST: &str = ".claude-plugin/plugin.json";
const MCP_FILE: &str = ".mcp.json";
const CONVERTED: &str = "plugin.json";

const MAX_PROJECT_FILE: u64 = 1024 * 1024;

#[derive(Deserialize)]
struct Listed {
    name: String,
    enabled: bool,
    version: Option<String>,
    path: PathBuf,
}

impl AgyPlugins {
    async fn install_from(&self, at: At<'_>, folder: &Path) -> Result<Ran, PluginError> {
        let (command, run) = run_cli(
            self,
            at,
            at.hub.work,
            &["plugin", "install"],
            &[folder.as_os_str()],
        )
        .await?;
        Ok(Ran::new(command, &run))
    }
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
        let (command, run) = run_cli(
            self,
            at,
            at.hub.work,
            &["plugin", "list"],
            &["--json".as_ref()],
        )
        .await?;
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
        self.install_from(at, &folder).await
    }

    async fn enable(&self, at: At<'_>, name: &str) -> Result<Ran, PluginError> {
        let (command, run) = run_cli(
            self,
            at,
            at.hub.work,
            &["plugin", "enable"],
            &[name.as_ref()],
        )
        .await?;
        Ok(Ran::new(command, &run))
    }

    async fn disable(&self, at: At<'_>, name: &str) -> Result<Ran, PluginError> {
        self.uninstall(at, name).await
    }

    async fn uninstall(&self, at: At<'_>, name: &str) -> Result<Ran, PluginError> {
        let (command, run) = run_cli(
            self,
            at,
            at.hub.work,
            &["plugin", "uninstall"],
            &[name.as_ref()],
        )
        .await?;
        Ok(Ran::new(command, &run))
    }

    async fn back_up(&self, ctx: AgentCtx<'_>, name: &str, to: &Path) -> Result<(), PluginError> {
        let from = installed_dir(&ctx.env.home, name);
        let to = to.to_path_buf();
        reading(move || copy_whole(&from, &to)).await
    }

    /// agy keeps every plugin with a `plugin.json`, whatever it was installed from.
    fn version_in(&self, folder: &Path) -> Option<String> {
        let manifest = read_object(folder, CONVERTED).ok()??;
        manifest.get("version")?.as_str().map(str::to_string)
    }

    async fn put_back(&self, at: At<'_>, name: &str, from: &Path) -> Result<(), PluginError> {
        let ran = self.install_from(at, from).await?;
        if !ran.ok {
            return Err(ran.error());
        }
        let found = self.list(at).await?;
        if found.iter().any(|p| p.name == name && !p.ours) {
            Ok(())
        } else {
            Err(ran.error())
        }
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
        write_json(dir, CONVERTED, &Value::Object(kept))?;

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

    async fn list_project(&self, at: At<'_>, root: &Path) -> Result<Vec<ProjectCopy>, PluginError> {
        let (root, id) = (root.to_path_buf(), at.hub.id.to_string());
        reading(move || project::others(&root, &id)).await
    }

    fn plan_project(
        &self,
        at: ProjectAt<'_>,
        switches: &BTreeMap<String, bool>,
        before: &Written,
    ) -> Result<Plan, ProjectProblem> {
        project::plan(at, switches, before)
    }

    fn write_project(
        &self,
        at: ProjectAt<'_>,
        switches: &BTreeMap<String, bool>,
        before: &Written,
    ) -> Result<Written, NotWritten> {
        project::write(at, switches, before)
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

fn installed_dir(home: &Path, name: &str) -> PathBuf {
    Agy.default_dir(home).join("config/plugins").join(name)
}

fn copy_whole(from: &Path, to: &Path) -> Result<(), PluginError> {
    let is_there = || std::fs::symlink_metadata(to).is_ok();
    if is_there() {
        return Ok(());
    }
    let failed = |e| cannot_copy(from, &e);
    if !std::fs::symlink_metadata(from).map_err(failed)?.is_dir() {
        return Err(cannot_copy(from, &"it is not a folder"));
    }
    let parent = to.parent().unwrap_or(to);
    std::fs::create_dir_all(parent).map_err(failed)?;
    let temp = parent.join(format!(".tmp-{}", ulid::Ulid::new()));
    let copied = copy_all(from, &temp)
        .and_then(|()| hub_platform::rename_no_replace(&temp, to).map_err(failed));
    if copied.is_err() {
        let _ = std::fs::remove_dir_all(&temp);
        if is_there() {
            return Ok(());
        }
    }
    copied
}

fn copy_all(from: &Path, to: &Path) -> Result<(), PluginError> {
    let failed = |e| cannot_copy(from, &e);
    let meta = std::fs::symlink_metadata(from).map_err(failed)?;
    if meta.is_dir() {
        std::fs::create_dir(to).map_err(failed)?;
        for entry in std::fs::read_dir(from).map_err(failed)? {
            let entry = entry.map_err(failed)?;
            copy_all(&entry.path(), &to.join(entry.file_name()))?;
        }
        return Ok(());
    }
    if !meta.is_file() {
        return Err(cannot_copy(from, &"it is a link or a special file"));
    }
    // Not `fs::copy`, which on Windows makes a read-only file that cannot be deleted.
    let mut source = std::fs::File::open(from).map_err(failed)?;
    let mut target = std::fs::File::create_new(to).map_err(failed)?;
    if let Some(mode) = hub_platform::unix_mode(&meta) {
        hub_platform::set_unix_mode(to, mode).map_err(failed)?;
    }
    std::io::copy(&mut source, &mut target).map_err(failed)?;
    Ok(())
}

fn cannot_copy(path: &Path, why: &dyn std::fmt::Display) -> PluginError {
    PluginError::new(&format!("cannot copy {}: {why}", path.display()))
}

fn is_someone_elses(home: &Path, name: &str, hub: &str) -> bool {
    let dir = installed_dir(home, name);
    if !dir.is_dir() {
        return false;
    }
    match std::fs::read(dir.join(MARKER_FILE)) {
        Ok(bytes) => serde_json::from_slice::<Marker>(&bytes).is_ok_and(|marker| marker.hub != hub),
        Err(e) => e.kind() == ErrorKind::NotFound,
    }
}

fn project_file(dir: &Path) -> PathBuf {
    dir.join(".agents").join("plugins.json")
}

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

/// A path on Windows can then have both `\` and `/`, as agy's own do.
fn fill_in_root(value: &mut Value, root: &str) {
    match value {
        Value::String(text) => *text = text.replace(PLUGIN_ROOT.trim_end_matches('/'), root),
        Value::Array(all) => all.iter_mut().for_each(|v| fill_in_root(v, root)),
        Value::Object(all) => all.values_mut().for_each(|v| fill_in_root(v, root)),
        _ => {}
    }
}

/// Untrusted: whoever wrote the project wrote that file.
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
