//! Claude Code. Another account lives in another folder, picked with `CLAUDE_CONFIG_DIR`.
//!
//! Signed in when the folder has `.credentials.json`, or `.claude.json` has the key
//! `oauthAccount`. The default account's `.claude.json` is in the home folder
//! (`~/.claude.json`), not in `~/.claude/`; another folder has its own inside it.
//!
//! The account's e-mail is `oauthAccount.emailAddress` in that same `.claude.json` (the field
//! as of Claude Code 2.1.346); nothing else in the file is kept.
//!
//! The account's quota is read from Anthropic's usage endpoint with the folder's access token
//! (see `quota.rs`).

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use hub_agent_base::account::clean_email;
use hub_agent_base::adapters::project_files::set_strings;
use hub_agent_base::quota::BoxFuture;
use hub_agent_base::session::{AgentCtx, SessionDriver};
use hub_agent_base::sign_in::{SignInError, SignInIo};
use hub_agent_base::{
    AgentEnv, AgentKind, PromptFile, Status, VariablesFile, cli_not_found_hint, dir_missing_hint,
    not_signed_in_hint,
};
use serde::de::{IgnoredAny, MapAccess, Visitor};
use serde::{Deserialize, Deserializer};
use tokio::process::Command;

mod live;
mod paths;
mod plugins;
mod quota;
mod rename;
mod sessions;
mod sign_in;
mod title;
mod tool_details;
mod tool_title;
mod transcript;

#[cfg(test)]
mod tests;

pub struct Claude;

/// The account's settings, in its folder.
const SETTINGS_FILE: &str = "settings.json";

const DIR_NAME: &str = ".claude";
const DIR_PREFIX: &str = ".claude-";
const CREDENTIALS_FILE: &str = ".credentials.json";
const STATE_FILE: &str = ".claude.json";
const ACCOUNT_KEY: &str = "oauthAccount";

/// Visits a JSON object's keys and skips every value without keeping it.
struct HasKey(&'static str);

impl<'de> Visitor<'de> for HasKey {
    type Value = bool;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a JSON object")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<bool, A::Error> {
        let mut found = false;
        while let Some(key) = map.next_key::<String>()? {
            found |= key == self.0;
            map.next_value::<IgnoredAny>()?;
        }
        Ok(found)
    }
}

/// Whether `file` is a JSON object with the key `oauthAccount`. Unreadable, refused or broken
/// files count as without it; nothing from the file is kept or reported.
fn has_account_key(file: &Path) -> bool {
    let Ok(bytes) = fs::read(file) else {
        return false;
    };
    let mut de = serde_json::Deserializer::from_slice(&bytes);
    de.deserialize_map(HasKey(ACCOUNT_KEY)).unwrap_or(false) && de.end().is_ok()
}

fn state_file(home: &Path, dir: Option<&Path>) -> PathBuf {
    match dir {
        None => home.join(STATE_FILE),
        Some(d) => d.join(STATE_FILE),
    }
}

/// Only the e-mail is declared, so the rest of the file (tokens included) is skipped, not kept.
#[derive(Deserialize)]
struct State {
    #[serde(rename = "oauthAccount")]
    account: Option<Account>,
}

#[derive(Deserialize)]
struct Account {
    #[serde(rename = "emailAddress")]
    email: Option<String>,
}

fn email_in(file: &Path) -> Option<String> {
    let bytes = fs::read(file).ok()?;
    let state: State = serde_json::from_slice(&bytes).ok()?;
    clean_email(&state.account?.email?)
}

/// Points a `claude` command that is not a conversation at the account in `dir`.
fn set_account(cmd: &mut Command, dir: Option<&Path>) {
    // So the CLI does not take itself to run inside another Claude Code.
    cmd.env_remove("CLAUDECODE");
    match dir {
        Some(dir) => cmd.env("CLAUDE_CONFIG_DIR", dir),
        // One from the environment the Hub was started in would be another account's.
        None => cmd.env_remove("CLAUDE_CONFIG_DIR"),
    };
}

impl AgentKind for Claude {
    fn kind(&self) -> &'static str {
        "claude"
    }

    fn kind_name(&self) -> &'static str {
        "Claude Code"
    }

    fn executable(&self) -> &'static str {
        "claude"
    }

    fn custom_dir(&self) -> Option<&'static str> {
        Some("CLAUDE_CONFIG_DIR")
    }

    fn default_dir(&self, home: &Path) -> PathBuf {
        home.join(DIR_NAME)
    }

    fn prompt_file(&self) -> PromptFile {
        PromptFile {
            name: "CLAUDE.md",
            instead: None,
            max_bytes: None,
        }
    }

    fn variables_file(&self) -> Option<VariablesFile> {
        Some(VariablesFile {
            name: SETTINGS_FILE,
            edit: |text, set, unset| set_strings(text, SETTINGS_FILE, "env", set, unset),
        })
    }

    fn candidate_dirs(&self, home: &Path) -> Vec<PathBuf> {
        let Ok(entries) = fs::read_dir(home) else {
            return Vec::new();
        };
        entries
            .filter_map(Result::ok)
            .filter(|e| {
                let name = e.file_name();
                let name = name.to_string_lossy();
                name == DIR_NAME || name.starts_with(DIR_PREFIX)
            })
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect()
    }

    fn signed_in(&self, env: &AgentEnv, dir: Option<&Path>) -> bool {
        let home = &env.home;
        let folder = dir.map_or_else(|| self.default_dir(home), Path::to_path_buf);
        if folder.join(CREDENTIALS_FILE).exists() {
            return true;
        }
        has_account_key(&state_file(home, dir))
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
        &sessions::CLAUDE_SESSIONS
    }

    fn plugins(&self) -> &dyn hub_agent_base::plugins::PluginDriver {
        &plugins::CLAUDE_PLUGINS
    }

    fn quota(&self) -> Option<&dyn hub_agent_base::quota::QuotaReader> {
        Some(&quota::CLAUDE_QUOTA)
    }

    fn account_email<'a>(&'a self, ctx: AgentCtx<'a>) -> BoxFuture<'a, Option<String>> {
        let file = state_file(&ctx.env.home, ctx.dir);
        Box::pin(async move {
            tokio::task::spawn_blocking(move || email_in(&file))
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
