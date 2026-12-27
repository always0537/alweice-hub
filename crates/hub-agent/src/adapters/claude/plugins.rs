//! Claude Code's plugins, with `claude plugin ...` (as of Claude Code 2.1.356). Only the ones of
//! the user: a project's own are none of the Hub's business, and neither are the built-in ones.
//!
//! These are commands of the CLI, not part of the Agent SDK: the SDK (0.2.205) only loads plugin
//! folders for one session (`ClaudeAgentOptions.plugins`) and has nothing that installs or
//! switches them. Nor does it write a project's settings, so the Hub does that itself, in
//! `.claude/settings.local.json`, the user's own of the project's settings files.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;
use serde_json::Value;
use tokio::process::Command;

use super::{Claude, set_account};
use crate::adapters::plugins::{
    At, Driver, PluginCli, Ran, is_other_hubs, listed, plugin_id, run_cli, split_id,
};
use crate::adapters::project_files::{SingleFile, set_members};
use crate::plugins::{
    Found, NotWritten, Plan, PluginError, ProjectAt, ProjectProblem, Stamp, Written,
};
use crate::quota::mask;
use crate::session::AgentCtx;
use crate::{AgentKind, dir_path};

#[cfg(test)]
mod tests;

pub(super) static CLAUDE_PLUGINS: Driver<ClaudePlugins> = Driver(ClaudePlugins);

pub(super) struct ClaudePlugins;

const BUILT_IN: &str = "builtin";

const PROJECT_FILE: SingleFile = SingleFile {
    path: ".claude/settings.local.json",
    edit: |text, ending, wanted| set_members(text, "enabledPlugins", ending, wanted),
};

/// A plugin in `claude plugin list --json`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Listed {
    id: String,
    scope: String,
    enabled: bool,
    /// The version it had when it was installed.
    version: Option<String>,
    /// The version in the store now, which is the one Claude loads.
    folder_version: Option<String>,
    #[serde(default)]
    errors: Vec<String>,
}

fn found(listed: Listed, market: &str) -> Option<Found> {
    let (name, marketplace) = split_id(&listed.id);
    if listed.scope != "user" || marketplace.as_deref() == Some(BUILT_IN) {
        return None;
    }
    Some(Found {
        name,
        ours: marketplace.as_deref() == Some(market),
        from_other_hub: is_other_hubs(marketplace.as_deref(), market),
        // It keeps no copy.
        packed: None,
        marketplace,
        version: listed.folder_version.or(listed.version),
        enabled: listed.enabled,
        error: Some(mask(&listed.errors.join("; "))).filter(|error| !error.is_empty()),
    })
}

impl ClaudePlugins {
    async fn change(&self, at: At<'_>, verb: &str, name: &str) -> Result<Ran, PluginError> {
        let id = plugin_id(at, name);
        let rest = [&id, "--scope", "user", "--json"].map(AsRef::as_ref);
        let (command, run) = run_cli(self, at, &["plugin", verb], &rest).await?;
        Ok(Ran::new(command, &run))
    }
}

#[async_trait::async_trait]
impl PluginCli for ClaudePlugins {
    fn kind(&self) -> &'static dyn AgentKind {
        &Claude
    }

    /// It loads the plugin from the store itself.
    fn keeps_copy(&self) -> bool {
        false
    }

    fn set_env(&self, cmd: &mut Command, dir: Option<&Path>) {
        set_account(cmd, dir);
    }

    /// The plugins are in Claude Code's own format.
    fn usable(&self, _mcp: &BTreeMap<String, Value>) -> bool {
        true
    }

    async fn list(&self, at: At<'_>) -> Result<Vec<Found>, PluginError> {
        let (command, run) = run_cli(self, at, &["plugin", "list"], &["--json".as_ref()]).await?;
        let all: Vec<Listed> = listed(&command, &run)?;
        Ok(all
            .into_iter()
            .filter_map(|listed| found(listed, at.hub.market))
            .collect())
    }

    fn stamp(&self, ctx: AgentCtx<'_>) -> Option<Stamp> {
        let dir = dir_path(&Claude, &ctx.env.home, ctx.dir);
        let files = [
            "settings.json",
            "plugins/installed_plugins.json",
            "plugins/known_marketplaces.json",
        ];
        Stamp::of(&files.map(|file| dir.join(file)))
    }

    async fn add_store(&self, at: At<'_>) -> Result<(), PluginError> {
        let verb = ["plugin", "marketplace", "add"];
        let rest = [at.hub.store.as_os_str(), "--json".as_ref()];
        let (command, run) = run_cli(self, at, &verb, &rest).await?;
        let ran = Ran::new(command, &run);
        if ran.ok { Ok(()) } else { Err(ran.error()) }
    }

    async fn install(&self, at: At<'_>, name: &str) -> Result<Ran, PluginError> {
        self.change(at, "install", name).await
    }

    async fn enable(&self, at: At<'_>, name: &str) -> Result<Ran, PluginError> {
        self.change(at, "enable", name).await
    }

    async fn disable(&self, at: At<'_>, name: &str) -> Result<Ran, PluginError> {
        self.change(at, "disable", name).await
    }

    async fn uninstall(&self, at: At<'_>, name: &str) -> Result<Ran, PluginError> {
        self.change(at, "uninstall", name).await
    }

    async fn uninstall_own(
        &self,
        at: At<'_>,
        name: &str,
        marketplace: &str,
    ) -> Result<Ran, PluginError> {
        let id = format!("{name}@{marketplace}");
        let rest = [&id, "--scope", "user", "--keep-data", "--json"].map(AsRef::as_ref);
        let (command, run) = run_cli(self, at, &["plugin", "uninstall"], &rest).await?;
        Ok(Ran::new(command, &run))
    }

    fn has_saved_data(&self, ctx: AgentCtx<'_>, name: &str, marketplace: &str) -> bool {
        // As Claude Code names the folder.
        let folder: String = format!("{name}-{marketplace}")
            .chars()
            .map(|c| match c {
                'a'..='z' | 'A'..='Z' | '0'..='9' | '_' | '-' => c,
                _ => '-',
            })
            .collect();
        let data = dir_path(&Claude, &ctx.env.home, ctx.dir).join("plugins/data");
        std::fs::read_dir(data.join(folder)).is_ok_and(|mut all| all.next().is_some())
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
}
