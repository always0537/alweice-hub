//! Codex CLI (`codex`). Another account lives in another folder, picked with `CODEX_HOME`.
//!
//! Signed in when the folder has `auth.json` (written for a ChatGPT or API key sign-in while
//! credentials are kept in files), or when the folder's `config.toml` sets
//! `cli_auth_credentials_store` to `keyring` or `auto`: then the credentials may be in the
//! system keyring and no `auth.json` is written. The keyring itself is never looked at; an
//! account that is not really signed in shows up when its quota is read.

use std::fs;
use std::path::{Path, PathBuf};

use hub_agent_base::adapters::project_files::set_table_strings;
use hub_agent_base::quota::BoxFuture;
use hub_agent_base::session::{AgentCtx, SessionDriver};
use hub_agent_base::sign_in::{SignInError, SignInIo};
use hub_agent_base::{
    AgentEnv, AgentKind, PromptFile, Status, VariablesFile, cli_not_found_hint, dir_missing_hint,
    not_signed_in_hint,
};

mod account;
mod background;
mod history;
mod items;
mod limits;
mod live;
mod plugins;
mod quota;
mod rename;
mod requests;
mod server;
mod sessions;
mod sign_in;

#[cfg(test)]
mod tests;

pub struct Codex;

const DIR_NAME: &str = ".codex";
const DIR_PREFIX: &str = ".codex-";
const AUTH_FILE: &str = "auth.json";
const CONFIG_FILE: &str = "config.toml";
/// The table in it with the variables Codex gives the commands it runs.
const VARIABLES_TABLE: [&str; 2] = ["shell_environment_policy", "set"];
const STORE_KEY: &str = "cli_auth_credentials_store";

/// Whether `config.toml` in `folder` keeps credentials where `auth.json` may not exist.
/// An unreadable or broken file counts as not saying so.
fn keyring_store(folder: &Path) -> bool {
    let Ok(text) = fs::read_to_string(folder.join(CONFIG_FILE)) else {
        return false;
    };
    let Ok(table) = toml::from_str::<toml::Table>(&text) else {
        return false;
    };
    matches!(
        table.get(STORE_KEY).and_then(toml::Value::as_str),
        Some("keyring" | "auto")
    )
}

impl AgentKind for Codex {
    fn kind(&self) -> &'static str {
        "codex"
    }

    fn kind_name(&self) -> &'static str {
        "Codex"
    }

    fn executable(&self) -> &'static str {
        "codex"
    }

    fn custom_dir(&self) -> Option<&'static str> {
        Some("CODEX_HOME")
    }

    fn default_dir(&self, home: &Path) -> PathBuf {
        home.join(DIR_NAME)
    }

    fn prompt_file(&self) -> PromptFile {
        PromptFile {
            name: "AGENTS.md",
            instead: Some("AGENTS.override.md"),
            max_bytes: None,
        }
    }

    fn variables_file(&self) -> Option<VariablesFile> {
        Some(VariablesFile {
            name: CONFIG_FILE,
            edit: |text, set, unset| {
                set_table_strings(text, CONFIG_FILE, VARIABLES_TABLE, set, unset)
            },
        })
    }

    fn candidate_dirs(&self, home: &Path) -> Vec<PathBuf> {
        let Ok(entries) = fs::read_dir(home) else {
            return Vec::new();
        };
        let mut found: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .filter(|e| {
                let name = e.file_name();
                let name = name.to_string_lossy();
                name == DIR_NAME || name.starts_with(DIR_PREFIX)
            })
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        found.sort();
        found
    }

    fn signed_in(&self, env: &AgentEnv, dir: Option<&Path>) -> bool {
        let folder = hub_agent_base::dir_path(self, &env.home, dir);
        folder.join(AUTH_FILE).exists() || keyring_store(&folder)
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
        &sessions::CODEX_SESSIONS
    }

    fn plugins(&self) -> &dyn hub_agent_base::plugins::PluginDriver {
        &plugins::CODEX_PLUGINS
    }

    fn quota(&self) -> Option<&dyn hub_agent_base::quota::QuotaReader> {
        Some(&quota::CODEX_QUOTA)
    }

    fn account_email<'a>(&'a self, ctx: AgentCtx<'a>) -> BoxFuture<'a, Option<String>> {
        Box::pin(account::email(ctx))
    }

    fn sign_in<'a>(
        &'a self,
        ctx: AgentCtx<'a>,
        io: SignInIo,
    ) -> BoxFuture<'a, Result<(), SignInError>> {
        Box::pin(sign_in::sign_in(ctx, io))
    }
}
