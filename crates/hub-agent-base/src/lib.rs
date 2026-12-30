use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;

use adapters::project_files::Edited;
use plugins::ProjectProblem;
use quota::BoxFuture;
use session::AgentCtx;
use sign_in::{SignInError, SignInIo};

pub mod account;
pub mod adapters;
pub mod agent_mcp;
mod error;
mod kinds;
pub mod plugins;
pub mod quota;
pub mod registry;
mod scan;
pub mod session;
pub mod sign_in;

pub use error::{AgentError, ErrorClass};
pub use kinds::Kinds;
pub use scan::{Candidate, FoundCli, ScanResult, candidates, scan, version_from_line};

pub trait AgentKind: Send + Sync {
    fn kind(&self) -> &'static str;
    fn kind_name(&self) -> &'static str;
    fn executable(&self) -> &'static str;
    fn custom_dir(&self) -> Option<&'static str>;
    fn default_dir(&self, home: &Path) -> PathBuf;
    fn prompt_file(&self) -> PromptFile;
    fn variables_file(&self) -> Option<VariablesFile>;
    fn candidate_dirs(&self, home: &Path) -> Vec<PathBuf>;
    fn signed_in(&self, env: &AgentEnv, dir: Option<&Path>) -> bool;
    fn sign_in_changed(&self, env: &AgentEnv) {
        let _ = env;
    }
    fn hint(&self, status: Status, dir_path: &Path, is_default: bool) -> Option<String>;
    fn sessions(&self) -> &dyn session::SessionDriver;
    fn plugins(&self) -> &dyn plugins::PluginDriver;
    fn tool_wait(&self) -> Option<Duration> {
        None
    }
    fn quota(&self) -> Option<&dyn quota::QuotaReader>;
    fn account_email<'a>(&'a self, ctx: AgentCtx<'a>) -> BoxFuture<'a, Option<String>> {
        let _ = ctx;
        Box::pin(async { None })
    }
    /// Must be polled on a Tokio worker: on Linux the CLI ends with the thread that started it.
    fn sign_in<'a>(
        &'a self,
        ctx: AgentCtx<'a>,
        io: SignInIo,
    ) -> BoxFuture<'a, Result<(), SignInError>>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PromptFile {
    pub name: &'static str,
    pub instead: Option<&'static str>,
    /// The CLI reads no more of the file than this.
    pub max_bytes: Option<u64>,
}

#[derive(Debug, Clone, Copy)]
pub struct VariablesFile {
    pub name: &'static str,
    #[allow(clippy::type_complexity)]
    pub edit: fn(
        Option<&str>,
        &BTreeMap<String, String>,
        &BTreeSet<String>,
    ) -> Result<Edited, ProjectProblem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Ok,
    /// Also when the default folder does not exist: the CLI makes it when it first runs.
    NotSignedIn,
    CliNotFound,
    DirMissing,
}

pub fn not_signed_in_hint() -> String {
    "Sign in from Agent settings.".into()
}

pub fn cli_not_found_hint(executable: &str) -> String {
    format!("{executable} not found on PATH. Install it, then refresh.")
}

pub fn dir_missing_hint(dir: &Path) -> String {
    format!(
        "{} no longer exists. Restore it, or remove this agent.",
        dir.display()
    )
}

#[derive(Debug, Clone)]
pub struct AgentEnv {
    pub home: PathBuf,
    pub search_path: Option<OsString>,
}

impl AgentEnv {
    pub fn find_cli(&self, kind: &dyn AgentKind) -> Option<PathBuf> {
        hub_platform::find_executable(kind.executable(), self.search_path.as_deref())
    }
}

pub fn dir_path(kind: &dyn AgentKind, home: &Path, dir: Option<&Path>) -> PathBuf {
    dir.map_or_else(|| kind.default_dir(home), Path::to_path_buf)
}

pub fn make_default_dir(kind: &dyn AgentKind, ctx: AgentCtx<'_>) -> std::io::Result<()> {
    match ctx.dir {
        Some(_) => Ok(()),
        None => std::fs::create_dir_all(kind.default_dir(&ctx.env.home)),
    }
}

pub fn status(kind: &dyn AgentKind, env: &AgentEnv, dir: Option<&Path>) -> Status {
    status_with_cli(kind, env, dir, env.find_cli(kind).is_some())
}

pub fn status_with_cli(
    kind: &dyn AgentKind,
    env: &AgentEnv,
    dir: Option<&Path>,
    cli_found: bool,
) -> Status {
    let is_signed_in = || dir_path(kind, &env.home, dir).is_dir() && kind.signed_in(env, dir);
    match status_but_sign_in(kind, env, dir, cli_found) {
        Status::Ok if !is_signed_in() => Status::NotSignedIn,
        status => status,
    }
}

pub fn status_but_sign_in(
    kind: &dyn AgentKind,
    env: &AgentEnv,
    dir: Option<&Path>,
    cli_found: bool,
) -> Status {
    if !cli_found {
        Status::CliNotFound
    } else if dir.is_some() && !dir_path(kind, &env.home, dir).is_dir() {
        Status::DirMissing
    } else {
        Status::Ok
    }
}

pub fn resolve_dir(
    kind: &dyn AgentKind,
    home: &Path,
    raw: Option<&str>,
) -> Result<Option<PathBuf>, AgentError> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let path = hub_platform::normalize_dir(raw, home).map_err(|_| AgentError::DirNotAbsolute)?;
    let default = hub_platform::normalize_dir(&kind.default_dir(home).to_string_lossy(), home)
        .unwrap_or_else(|_| kind.default_dir(home));
    if hub_platform::dir_key(&path) == hub_platform::dir_key(&default) {
        return Ok(None);
    }
    if kind.custom_dir().is_none() {
        return Err(AgentError::DirNotSupported(kind.kind_name().to_string()));
    }
    Ok(Some(path))
}

pub fn dir_key(dir: Option<&Path>) -> String {
    dir.map(hub_platform::dir_key).unwrap_or_default()
}

pub const MAX_NAME_CHARS: usize = 40;

pub fn clean_name(raw: &str) -> Result<String, AgentError> {
    let name = raw.trim();
    let chars = name.chars().count();
    if chars == 0 || chars > MAX_NAME_CHARS {
        return Err(AgentError::InvalidName);
    }
    Ok(name.to_string())
}

pub fn name_key(name: &str) -> String {
    name.trim().to_lowercase()
}
