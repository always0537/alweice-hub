//! Codex's plugins (as of codex-cli 0.180.0): `codex plugin ...` installs and removes them,
//! `config/value/write` of a short-lived `codex app-server` switches them.
//!
//! What is installed is read from the account's `config.toml`, never written there:
//! `codex plugin list` has taken more than two minutes.
//!
//! For one project they are in the project's `.codex/config.toml`, which no command writes.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use hub_agent_base::adapters::plugins::{
    At, Driver, PluginCli, Ran, is_other_hubs, known_to_load, make_work_folder, plugin_id, reading,
    run_cli, split_id,
};
use hub_agent_base::adapters::project_files::{SingleFile, set_tables};
use hub_agent_base::plugins::{
    Found, Marker, NotWritten, Plan, PluginError, ProjectAt, ProjectProblem, Written,
};
use hub_agent_base::session::{AgentCtx, DriverError};
use hub_agent_base::{AgentKind, cli_not_found_hint, dir_path};
use serde_json::{Value, json};
use tokio::process::Command;

use super::server::{ShortLived, set_account};
use super::{CONFIG_FILE, Codex};

#[cfg(test)]
mod tests;

pub(super) static CODEX_PLUGINS: Driver<CodexPlugins> = Driver(CodexPlugins);

pub(super) struct CodexPlugins;

/// What Codex says when it knows the marketplace from another folder. The only text of a CLI
/// that is looked at: nothing else tells this failure from others.
const OTHER_SOURCE: &str = "different source";

const PROJECT_FILE: SingleFile = SingleFile {
    path: ".codex/config.toml",
    edit: set_tables,
};

/// How a version starts that the Hub made up, from the commit, for a plugin that names none.
const MADE_UP: &str = "0.0.0-g";

/// The plugins in the account folder `dir`. A `config.toml` that cannot be read is an error, so
/// that the user learns why nothing is listed; a missing one is an account without plugins.
fn installed(dir: &Path, market: &str) -> Result<Vec<Found>, PluginError> {
    let unreadable = |why: &str| PluginError::new(&format!("couldn't read {CONFIG_FILE}: {why}"));
    let text = match std::fs::read_to_string(dir.join(CONFIG_FILE)) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(unreadable(&e.to_string())),
    };
    // Only the message: the whole error quotes the line, which may hold a secret.
    let config: toml::Table = toml::from_str(&text).map_err(|e| unreadable(e.message()))?;
    let Some(plugins) = config.get("plugins").and_then(toml::Value::as_table) else {
        return Ok(Vec::new());
    };
    let found = plugins.iter().map(|(id, settings)| {
        let (name, marketplace) = split_id(id);
        let copy = marketplace
            .as_deref()
            .and_then(|marketplace| copy(dir, marketplace, &name));
        Found {
            name,
            ours: marketplace.as_deref() == Some(market),
            from_other_hub: is_other_hubs(marketplace.as_deref(), market),
            packed: copy.as_deref().and_then(Marker::read),
            marketplace,
            version: copy.as_deref().and_then(version),
            enabled: settings
                .get("enabled")
                .and_then(toml::Value::as_bool)
                .unwrap_or(true),
            error: None,
        }
    });
    Ok(found.collect())
}

/// Whether the account in the folder `dir` trusts the project at `root`: only then does Codex read
/// the project's own `config.toml`.
fn is_trusted(dir: &Path, root: &Path) -> bool {
    let text = std::fs::read_to_string(dir.join(CONFIG_FILE)).unwrap_or_default();
    let config: toml::Table = toml::from_str(&text).unwrap_or_default();
    let projects = config.get("projects").and_then(toml::Value::as_table);
    let mut projects = projects.into_iter().flatten();
    let key = |path: &Path| {
        let path = path.to_string_lossy();
        // As Windows spells a path it has resolved.
        let path = path.strip_prefix(r"\\?\").unwrap_or(&path);
        let path = hub_platform::normalize_dir(path, dir).unwrap_or_else(|_| path.into());
        hub_platform::dir_key(&path)
    };
    let root = key(root);
    projects.any(|(path, settings)| {
        let level = settings.get("trust_level").and_then(toml::Value::as_str);
        level == Some("trusted") && key(Path::new(path)) == root
    })
}

/// The copy Codex keeps of a plugin, in a folder named after its version. An update while the
/// plugin is in use leaves the old one there for a while: the last changed one counts.
fn copy(dir: &Path, marketplace: &str, name: &str) -> Option<PathBuf> {
    let copies = dir.join("plugins/cache").join(marketplace).join(name);
    std::fs::read_dir(copies)
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let meta = entry.metadata().ok().filter(|meta| meta.is_dir())?;
            Some((meta.modified().ok()?, entry.path()))
        })
        .max()
        .map(|(_, copy)| copy)
}

/// The version of the plugin in the folder `copy`; `None` for one the Hub made up.
fn version(copy: &Path) -> Option<String> {
    let version = copy.file_name()?.to_string_lossy();
    (!version.starts_with(MADE_UP)).then(|| version.into_owned())
}

fn driver_error(error: DriverError) -> PluginError {
    match error {
        DriverError::CliNotFound => PluginError::new(&cli_not_found_hint(Codex.executable())),
        DriverError::Rejected(why) => PluginError::new(&why),
        other => PluginError::new(&other.to_string()),
    }
}

impl CodexPlugins {
    async fn plugin(
        &self,
        at: At<'_>,
        verb: &[&str],
        what: impl AsRef<OsStr> + Send,
    ) -> Result<Ran, PluginError> {
        let (command, run) = run_cli(
            self,
            at,
            at.hub.work,
            verb,
            &[what.as_ref(), "--json".as_ref()],
        )
        .await?;
        Ok(Ran::new(command, &run))
    }

    async fn switch(&self, at: At<'_>, name: &str, on: bool) -> Result<Ran, PluginError> {
        let command = "codex config/value/write".to_string();
        // Codex would write the setting all the same, and by that the plugin counts as installed.
        let found = self.list(at).await?;
        if !found.iter().any(|p| p.ours && p.name == name) {
            return Ok(Ran {
                command,
                ok: false,
                message: Some(format!("{name} is not installed")),
            });
        }
        make_work_folder(at.hub)?;
        let mut codex = ShortLived::start_in(at.ctx, at.hub.work)
            .await
            .map_err(driver_error)?;
        let params = json!({
            "keyPath": format!("plugins.\"{}\".enabled", plugin_id(at, name)),
            "value": on,
            "mergeStrategy": "replace",
        });
        let written = codex.call("config/value/write", params).await;
        codex.end().await;
        Ok(Ran {
            command,
            ok: written.is_ok(),
            message: written.err().map(|e| driver_error(e).message),
        })
    }
}

#[async_trait::async_trait]
impl PluginCli for CodexPlugins {
    fn kind(&self) -> &'static dyn AgentKind {
        &Codex
    }

    fn set_env(&self, cmd: &mut Command, dir: Option<&Path>) {
        set_account(cmd, dir);
    }

    fn usable(&self, mcp: &BTreeMap<String, Value>) -> bool {
        mcp.values().all(|server| known_to_load(server, None))
    }

    async fn list(&self, at: At<'_>) -> Result<Vec<Found>, PluginError> {
        let dir = dir_path(&Codex, &at.ctx.env.home, at.ctx.dir);
        let market = at.hub.market.to_string();
        reading(move || installed(&dir, &market)).await
    }

    async fn add_store(&self, at: At<'_>) -> Result<(), PluginError> {
        let add = ["plugin", "marketplace", "add"];
        let mut ran = self.plugin(at, &add, at.hub.store).await?;
        let moved = |ran: &Ran| {
            ran.message
                .as_ref()
                .is_some_and(|m| m.contains(OTHER_SOURCE))
        };
        if !ran.ok && moved(&ran) {
            // The plugins installed from it stay as they are, on or off.
            let remove = ["plugin", "marketplace", "remove"];
            self.plugin(at, &remove, at.hub.market).await?;
            ran = self.plugin(at, &add, at.hub.store).await?;
        }
        if ran.ok { Ok(()) } else { Err(ran.error()) }
    }

    async fn install(&self, at: At<'_>, name: &str) -> Result<Ran, PluginError> {
        self.plugin(at, &["plugin", "add"], plugin_id(at, name))
            .await
    }

    async fn enable(&self, at: At<'_>, name: &str) -> Result<Ran, PluginError> {
        self.switch(at, name, true).await
    }

    async fn disable(&self, at: At<'_>, name: &str) -> Result<Ran, PluginError> {
        self.switch(at, name, false).await
    }

    async fn uninstall(&self, at: At<'_>, name: &str) -> Result<Ran, PluginError> {
        self.plugin(at, &["plugin", "remove"], plugin_id(at, name))
            .await
    }

    async fn uninstall_own(
        &self,
        at: At<'_>,
        name: &str,
        marketplace: &str,
    ) -> Result<Ran, PluginError> {
        let id = format!("{name}@{marketplace}");
        self.plugin(at, &["plugin", "remove"], id).await
    }
    fn plan_project(
        &self,
        at: ProjectAt<'_>,
        switches: &BTreeMap<String, bool>,
        before: &Written,
    ) -> Result<Plan, ProjectProblem> {
        PROJECT_FILE.plan(at, switches, before)
    }

    fn write_project(
        &self,
        at: ProjectAt<'_>,
        switches: &BTreeMap<String, bool>,
        before: &Written,
    ) -> Result<Written, NotWritten> {
        PROJECT_FILE.write(at, switches, before)
    }

    fn is_untrusted(&self, ctx: AgentCtx<'_>, root: &Path) -> bool {
        !is_trusted(&dir_path(&Codex, &ctx.env.home, ctx.dir), root)
    }
}
