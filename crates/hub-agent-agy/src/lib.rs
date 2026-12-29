//! Antigravity CLI (`agy`). Only its default folder, `~/.gemini`: `agy` has no way to point at
//! another folder, so a terminal taking over a conversation could not reach the same account.
//!
//! Signed in when `~/.gemini/antigravity-cli/` holds `antigravity-oauth-token` or, since a newer
//! agy, `antigravity-oauth-token-unified`; without either, when `agy login --status` says so (see
//! `login_status.rs`). (`~/.gemini/oauth_creds.json` belongs to Gemini CLI and says nothing about
//! agy.) The account's e-mail is in what `agy login --status` prints; the files are never read.
//!
//! The account's quota is read with `agy -p /usage` in an empty folder (see `quota.rs`).

use std::path::{Path, PathBuf};
use std::time::Duration;

use hub_agent_base::quota::BoxFuture;
use hub_agent_base::session::{AgentCtx, SessionDriver};
use hub_agent_base::sign_in::{SignInError, SignInIo};
use hub_agent_base::{
    AgentEnv, AgentKind, PromptFile, Status, VariablesFile, cli_not_found_hint, dir_missing_hint,
    not_signed_in_hint,
};

mod background;
mod live;
mod login_status;
mod plugins;
mod quota;
mod reading;
mod sessions;
mod sign_in;
mod tools;

#[cfg(test)]
mod tests;

pub struct Agy;

const DIR_NAME: &str = ".gemini";
const TOKEN_DIR: &str = "antigravity-cli";
const TOKEN_FILES: [&str; 2] = ["antigravity-oauth-token", "antigravity-oauth-token-unified"];

/// The files that say agy is signed in when either exists.
fn token_files(home: &Path) -> [PathBuf; 2] {
    let folder = Agy.default_dir(home).join(TOKEN_DIR);
    TOKEN_FILES.map(|name| folder.join(name))
}

impl AgentKind for Agy {
    fn kind(&self) -> &'static str {
        "agy"
    }

    fn kind_name(&self) -> &'static str {
        "Antigravity CLI"
    }

    fn executable(&self) -> &'static str {
        "agy"
    }

    fn custom_dir(&self) -> Option<&'static str> {
        None
    }

    fn default_dir(&self, home: &Path) -> PathBuf {
        home.join(DIR_NAME)
    }

    fn prompt_file(&self) -> PromptFile {
        PromptFile {
            name: "AGENTS.md",
            instead: None,
            // Measured with agy 1.6.4: what comes after is cut off.
            max_bytes: Some(24_000),
        }
    }

    fn variables_file(&self) -> Option<VariablesFile> {
        None
    }

    fn candidate_dirs(&self, home: &Path) -> Vec<PathBuf> {
        let dir = self.default_dir(home);
        if dir.is_dir() { vec![dir] } else { Vec::new() }
    }

    fn signed_in(&self, env: &AgentEnv, _dir: Option<&Path>) -> bool {
        login_status::signed_in(env)
    }

    fn sign_in_changed(&self, env: &AgentEnv) {
        login_status::forget(&env.home);
    }

    fn hint(&self, status: Status, dir_path: &Path, _is_default: bool) -> Option<String> {
        match status {
            Status::Ok => None,
            Status::NotSignedIn => Some(not_signed_in_hint()),
            Status::CliNotFound => Some(cli_not_found_hint(self.executable())),
            Status::DirMissing => Some(dir_missing_hint(dir_path)),
        }
    }

    fn sessions(&self) -> &dyn SessionDriver {
        &sessions::AGY_SESSIONS
    }

    fn plugins(&self) -> &dyn hub_agent_base::plugins::PluginDriver {
        &plugins::AGY_PLUGINS
    }

    /// agy 1.6.4 gives up after 180 seconds, whatever its settings say.
    fn tool_wait(&self) -> Option<Duration> {
        Some(Duration::from_secs(170))
    }

    fn quota(&self) -> Option<&dyn hub_agent_base::quota::QuotaReader> {
        Some(&quota::AGY_QUOTA)
    }

    fn account_email<'a>(&'a self, ctx: AgentCtx<'a>) -> BoxFuture<'a, Option<String>> {
        let env = ctx.env.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || login_status::email(&env))
                .await
                .ok()
                .flatten()
        })
    }

    fn sign_in<'a>(
        &'a self,
        ctx: AgentCtx<'a>,
        io: SignInIo,
    ) -> BoxFuture<'a, Result<(), SignInError>> {
        Box::pin(sign_in::sign_in(ctx, io))
    }
}
