//! As of Claude Code 2.1.356. `claude plugin list` says of a project's plugin whether it is on
//! where the command runs, not in the project: the project's own files are read for that. The SDK
//! (0.2.205) only loads plugin folders for one session and has nothing that lists, installs,
//! switches or uninstalls them, nor does it write a project's settings.

use std::collections::BTreeMap;
use std::path::Path;

use hub_agent_base::adapters::plugins::{
    At, Driver, PluginCli, Ran, is_other_hubs, listed, plugin_id, reading, run_cli, split_id,
};
use hub_agent_base::adapters::project_files::{Project, SingleFile, member_flag, set_members};
use hub_agent_base::plugins::{
    Found, NotWritten, Plan, PluginError, ProjectAt, ProjectCopy, ProjectProblem, Stamp, Written,
    unsupported,
};
use hub_agent_base::quota::mask;
use hub_agent_base::session::AgentCtx;
use hub_agent_base::{AgentKind, dir_path};
use hub_platform::{dir_key, normalize_dir};
use serde::Deserialize;
use serde_json::Value;
use tokio::process::Command;

use super::{Claude, SETTINGS_FILE, set_account};

#[cfg(test)]
mod tests;

pub(super) static CLAUDE_PLUGINS: Driver<ClaudePlugins> = Driver(ClaudePlugins);

pub(super) struct ClaudePlugins;

const BUILT_IN: &str = "builtin";

const ENABLED: &str = "enabledPlugins";

const LOCAL_FILE: &str = ".claude/settings.local.json";

const PROJECT_FILE: SingleFile = SingleFile {
    path: LOCAL_FILE,
    edit: |text, ending, wanted| set_members(text, ENABLED, ending, wanted),
};

/// The first file that says something of a plugin counts.
const PROJECT_SCOPES: [(&str, &str); 2] =
    [("local", LOCAL_FILE), ("project", ".claude/settings.json")];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Listed {
    id: String,
    scope: String,
    project_path: Option<String>,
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
    if marketplace.as_deref() == Some(BUILT_IN) {
        return None;
    }
    Some(Found {
        name,
        ours: marketplace.as_deref() == Some(market),
        from_other_hub: is_other_hubs(marketplace.as_deref(), market),
        packed: None,
        marketplace,
        version: listed.folder_version.or(listed.version),
        enabled: listed.enabled,
        error: Some(mask(&listed.errors.join("; "))).filter(|error| !error.is_empty()),
    })
}

fn of_project(all: Vec<Listed>, market: &str, home: &Path, root: &Path) -> Vec<ProjectCopy> {
    let key = dir_key(root);
    let is_there = |listed: &Listed| {
        let path = listed.project_path.as_deref();
        let path = path.and_then(|path| normalize_dir(path, home).ok());
        path.is_some_and(|path| dir_key(&path) == key)
    };
    let mut all: Vec<Listed> = all.into_iter().filter(is_there).collect();
    let project = Project::new(root, root);
    let texts = PROJECT_SCOPES.map(|(_, file)| project.read(file).ok().flatten());
    let is_on = |id: &str| {
        let mut said = texts.iter().flatten();
        let said = said.find_map(|text| member_flag(text, ENABLED, id).ok().flatten());
        said.unwrap_or(false)
    };

    let mut copies: Vec<ProjectCopy> = Vec::new();
    for (scope, file) in PROJECT_SCOPES {
        for listed in all.extract_if(.., |listed| listed.scope == scope) {
            let enabled = is_on(&listed.id);
            let Some(found) = found(listed, market).filter(|found| !found.ours) else {
                continue;
            };
            let is_it = |copy: &&mut ProjectCopy| {
                copy.found.name == found.name && copy.found.marketplace == found.marketplace
            };
            match copies.iter_mut().find(is_it) {
                Some(copy) if copy.files.iter().any(|there| there == file) => {}
                Some(copy) => copy.files.push(file.to_string()),
                None => copies.push(ProjectCopy {
                    found: Found { enabled, ..found },
                    files: vec![file.to_string()],
                }),
            }
        }
    }
    copies
}

impl ClaudePlugins {
    async fn all(&self, at: At<'_>) -> Result<Vec<Listed>, PluginError> {
        let verb = ["plugin", "list"];
        let (command, run) = run_cli(self, at, at.hub.work, &verb, &["--json".as_ref()]).await?;
        listed(&command, &run)
    }

    async fn change(&self, at: At<'_>, verb: &str, name: &str) -> Result<Ran, PluginError> {
        let id = plugin_id(at, name);
        let rest = [&id, "--scope", "user", "--json"].map(AsRef::as_ref);
        let (command, run) = run_cli(self, at, at.hub.work, &["plugin", verb], &rest).await?;
        Ok(Ran::new(command, &run))
    }
}

#[async_trait::async_trait]
impl PluginCli for ClaudePlugins {
    fn kind(&self) -> &'static dyn AgentKind {
        &Claude
    }

    /// Claude Code loads the plugin from the store itself.
    fn keeps_copy(&self) -> bool {
        false
    }

    fn set_env(&self, cmd: &mut Command, dir: Option<&Path>) {
        set_account(cmd, dir);
    }

    fn usable(&self, _mcp: &BTreeMap<String, Value>) -> bool {
        true
    }

    async fn list(&self, at: At<'_>) -> Result<Vec<Found>, PluginError> {
        let all = self.all(at).await?;
        Ok(all
            .into_iter()
            .filter(|listed| listed.scope == "user")
            .filter_map(|listed| found(listed, at.hub.market))
            .collect())
    }

    fn stamp(&self, ctx: AgentCtx<'_>) -> Option<Stamp> {
        let dir = dir_path(&Claude, &ctx.env.home, ctx.dir);
        let files = [
            SETTINGS_FILE,
            "plugins/installed_plugins.json",
            "plugins/known_marketplaces.json",
        ];
        Stamp::of(&files.map(|file| dir.join(file)))
    }

    async fn add_store(&self, at: At<'_>) -> Result<(), PluginError> {
        let verb = ["plugin", "marketplace", "add"];
        let rest = [at.hub.store.as_os_str(), "--json".as_ref()];
        let (command, run) = run_cli(self, at, at.hub.work, &verb, &rest).await?;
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
        let (command, run) =
            run_cli(self, at, at.hub.work, &["plugin", "uninstall"], &rest).await?;
        Ok(Ran::new(command, &run))
    }

    async fn list_project(&self, at: At<'_>, root: &Path) -> Result<Vec<ProjectCopy>, PluginError> {
        let all = self.all(at).await?;
        let (market, home) = (at.hub.market.to_string(), at.ctx.env.home.clone());
        let root = root.to_path_buf();
        reading(move || Ok(of_project(all, &market, &home, &root))).await
    }

    /// The CLI takes a project's plugin from the folder it runs in.
    async fn uninstall_from_project(
        &self,
        at: At<'_>,
        root: &Path,
        copy: &ProjectCopy,
        marketplace: &str,
    ) -> Result<Ran, PluginError> {
        let id = format!("{}@{marketplace}", copy.found.name);
        let mut failed = None;
        let mut last = None;
        for (scope, file) in PROJECT_SCOPES {
            if !copy.files.iter().any(|there| there == file) {
                continue;
            }
            let rest = [&id, "--scope", scope, "--keep-data", "--json"].map(AsRef::as_ref);
            let (command, run) = run_cli(self, at, root, &["plugin", "uninstall"], &rest).await?;
            let ran = Ran::new(command, &run);
            match ran.ok {
                true => last = Some(ran),
                false => failed = failed.or(Some(ran)),
            }
        }
        failed.or(last).ok_or_else(unsupported)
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
