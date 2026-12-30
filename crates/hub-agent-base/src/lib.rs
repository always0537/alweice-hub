//! What every kind of agent shares: the [`AgentKind`] an adapter implements, the rules for an
//! agent's folder and name, its status, the agents registry, the scan for agents, and the helpers of
//! the adapters ([`adapters`]).
//!
//! Nothing outside the adapters looks at which kind an agent is: everything kind-specific (display
//! name, executable, default folder, whether another folder can be used, sign-in check, hints)
//! comes through [`AgentKind`].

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

/// One kind of agent CLI. Adding a kind is one crate implementing this and one line in
/// `hub_agent::adapters::ALL`.
pub trait AgentKind: Send + Sync {
    /// The id used in the API and the CLI.
    fn kind(&self) -> &'static str;
    /// What people call it.
    fn kind_name(&self) -> &'static str;
    /// The executable looked for on PATH.
    fn executable(&self) -> &'static str;
    /// The environment variable that points the CLI at another folder; `None` when only the
    /// default folder can be used.
    fn custom_dir(&self) -> Option<&'static str>;
    fn default_dir(&self, home: &Path) -> PathBuf;
    /// The file this kind reads its standing instructions from at the start of every conversation.
    fn prompt_file(&self) -> PromptFile;
    /// Where this kind's settings take environment variables; `None` when they take none: only a
    /// launch gives them.
    fn variables_file(&self) -> Option<VariablesFile>;
    /// Folders that look like this kind's; only folders that exist.
    fn candidate_dirs(&self, home: &Path) -> Vec<PathBuf>;
    /// Whether the account in `dir` (`None`: the default folder) is signed in: whether files or
    /// keys exist, or what the kind's CLI says; never looks at credentials. May run the CLI and
    /// block the thread for seconds: call it off the async threads.
    fn signed_in(&self, env: &AgentEnv, dir: Option<&Path>) -> bool;
    /// The account at `env` was just signed in or out: forget anything kept about it, so the
    /// next [`AgentKind::signed_in`] looks again. Never blocks: async threads call it.
    fn sign_in_changed(&self, env: &AgentEnv) {
        let _ = env;
    }
    /// How to fix `status`; `None` for [`Status::Ok`].
    fn hint(&self, status: Status, dir_path: &Path, is_default: bool) -> Option<String>;
    /// How this kind's sessions are read. An adapter that cannot read them yet returns
    /// [`session::UNSUPPORTED`].
    fn sessions(&self) -> &dyn session::SessionDriver;
    /// How this kind's plugins are managed. An adapter that cannot do it yet returns
    /// [`plugins::UNSUPPORTED`].
    fn plugins(&self) -> &dyn plugins::PluginDriver;
    /// How long this kind waits for one call of the Hub's tools before it gives up; `None` when it
    /// waits as long as the user may take.
    fn tool_wait(&self) -> Option<Duration> {
        None
    }
    /// How this kind's account quota is read; `None` for a kind that has none.
    fn quota(&self) -> Option<&dyn quota::QuotaReader>;
    /// The e-mail of the account signed in at `ctx`, for the usage panel; `None` when there is
    /// none or it cannot be read. Never logs, never returns anything else from what it reads.
    fn account_email<'a>(&'a self, ctx: AgentCtx<'a>) -> BoxFuture<'a, Option<String>> {
        let _ = ctx;
        Box::pin(async { None })
    }
    /// Signs the account at `ctx` in with the kind's own CLI, talking to the user through `io`.
    /// Makes the default folder when that is the account's and it is missing; never another one.
    ///
    /// The sign-in is over when the future is; dropping the future cancels it and ends every
    /// process it started. There is no limit on how long the user may take. Must be polled on a
    /// thread that lives on (a Tokio worker), never inside `spawn_blocking`: on Linux the CLI
    /// ends with the thread that started it (`hub_platform::spawn_grouped_tied`).
    fn sign_in<'a>(
        &'a self,
        ctx: AgentCtx<'a>,
        io: SignInIo,
    ) -> BoxFuture<'a, Result<(), SignInError>>;
}

/// Where a kind keeps an agent's standing instructions (its system prompt).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PromptFile {
    /// In the agent's folder.
    pub name: &'static str,
    /// Read instead of `name` when it says anything.
    pub instead: Option<&'static str>,
    /// The CLI reads no more of the file than this.
    pub max_bytes: Option<u64>,
}

/// The settings file of a kind that takes environment variables, and how they are changed in it.
#[derive(Debug, Clone, Copy)]
pub struct VariablesFile {
    /// In the agent's folder.
    pub name: &'static str,
    /// Sets the variables of the first, takes out those of the second; the rest stays as written.
    /// No name is in both. The text (`None`: there is no file) comes without a byte order mark.
    /// Never [`Edited::Gone`]; what goes wrong is [`ProjectProblem::Failed`], which says nothing
    /// of what is in the file.
    #[allow(clippy::type_complexity)]
    pub edit: fn(
        Option<&str>,
        &BTreeMap<String, String>,
        &BTreeSet<String>,
    ) -> Result<Edited, ProjectProblem>,
}

/// An agent's state, checked each time agents are listed, in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// The CLI is on PATH, the folder exists and the account is signed in.
    Ok,
    /// Also when the default folder does not exist: the CLI makes it when it first runs.
    NotSignedIn,
    CliNotFound,
    /// A folder other than the default does not exist.
    DirMissing,
}

/// The hint for [`Status::NotSignedIn`], shared by the adapters.
pub fn not_signed_in_hint() -> String {
    "Sign in from Agent settings.".into()
}

/// The hint for [`Status::CliNotFound`], shared by the adapters.
pub fn cli_not_found_hint(executable: &str) -> String {
    format!("{executable} not found on PATH. Install it, then refresh.")
}

/// The hint for [`Status::DirMissing`], shared by the adapters.
pub fn dir_missing_hint(dir: &Path) -> String {
    format!(
        "{} no longer exists. Restore it, or remove this agent.",
        dir.display()
    )
}

/// Where agents are looked at: the home folder and the PATH value searched for CLIs.
#[derive(Debug, Clone)]
pub struct AgentEnv {
    pub home: PathBuf,
    /// `None` finds no CLI.
    pub search_path: Option<OsString>,
}

impl AgentEnv {
    pub fn find_cli(&self, kind: &dyn AgentKind) -> Option<PathBuf> {
        hub_platform::find_executable(kind.executable(), self.search_path.as_deref())
    }
}

/// The folder an agent uses: `dir`, or the kind's default folder when `None`.
pub fn dir_path(kind: &dyn AgentKind, home: &Path, dir: Option<&Path>) -> PathBuf {
    dir.map_or_else(|| kind.default_dir(home), Path::to_path_buf)
}

/// Makes the kind's default folder when `ctx` is that account and it is missing: a CLI never
/// used has none yet. Another folder is the user's to make.
pub fn make_default_dir(kind: &dyn AgentKind, ctx: AgentCtx<'_>) -> std::io::Result<()> {
    match ctx.dir {
        Some(_) => Ok(()),
        None => std::fs::create_dir_all(kind.default_dir(&ctx.env.home)),
    }
}

/// Checks in order: CLI on PATH, folder exists, signed in. Blocks like [`AgentKind::signed_in`].
pub fn status(kind: &dyn AgentKind, env: &AgentEnv, dir: Option<&Path>) -> Status {
    status_with_cli(kind, env, dir, env.find_cli(kind).is_some())
}

/// [`status`] when whether the CLI is on PATH is already known.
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

/// [`status_with_cli`], but [`Status::Ok`] also for one that is not signed in. Runs no CLI.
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

/// The folder a request asked for, as stored: `None` for the default folder. `raw` must be
/// `None`, absolute, or start with `~`; it is normalized (`hub_platform::normalize_dir`), and a
/// path equal to the default folder becomes `None`. A kind without [`AgentKind::custom_dir`]
/// accepts only its default folder.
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

/// What finds a duplicate folder: `""` for the default folder, otherwise
/// `hub_platform::dir_key` of the normalized path.
pub fn dir_key(dir: Option<&Path>) -> String {
    dir.map(hub_platform::dir_key).unwrap_or_default()
}

pub const MAX_NAME_CHARS: usize = 40;

/// The name without surrounding whitespace; 1 to 40 characters.
pub fn clean_name(raw: &str) -> Result<String, AgentError> {
    let name = raw.trim();
    let chars = name.chars().count();
    if chars == 0 || chars > MAX_NAME_CHARS {
        return Err(AgentError::InvalidName);
    }
    Ok(name.to_string())
}

/// What finds a duplicate name: the name case-folded.
pub fn name_key(name: &str) -> String {
    name.trim().to_lowercase()
}
