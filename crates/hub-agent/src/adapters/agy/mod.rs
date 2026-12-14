//! Antigravity CLI (`agy`). Only its default folder, `~/.gemini`: `agy` has no way to point at
//! another folder, so a terminal taking over a conversation could not reach the same account.
//!
//! Signed in when `~/.gemini/antigravity-cli/antigravity-oauth-token` exists.
//! (`~/.gemini/oauth_creds.json` belongs to Gemini CLI and says nothing about agy.) This check
//! comes from the file's name and modification time; it was not tested by signing out and in.
//!
//! The account's quota is read with `agy -p /usage` in an empty folder (see `quota.rs`).
//!
//! The token file's `id_token_email` is the account's e-mail (the field as of agy 1.5.30). It
//! is not a public format, so a change in agy means no e-mail; nothing else in the file is kept.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::account::clean_email;
use crate::quota::BoxFuture;
use crate::session::{AgentCtx, SessionDriver};
use crate::{AgentKind, Status, cli_not_found_hint, dir_missing_hint};

mod background;
mod live;
mod quota;
mod sessions;
mod tools;

#[cfg(test)]
mod tests;

pub struct Agy;

const DIR_NAME: &str = ".gemini";
const TOKEN_FILE: [&str; 2] = ["antigravity-cli", "antigravity-oauth-token"];

/// The file that exists while agy is signed in (`~/.gemini/antigravity-cli/...`).
fn token_file(home: &Path) -> PathBuf {
    TOKEN_FILE
        .iter()
        .fold(Agy.default_dir(home), |p, part| p.join(part))
}

/// Only the e-mail is declared, so the token and the rest of the file are skipped, not kept.
#[derive(Deserialize)]
struct TokenFile {
    id_token_email: Option<String>,
}

fn email_in(file: &Path) -> Option<String> {
    let bytes = fs::read(file).ok()?;
    let token: TokenFile = serde_json::from_slice(&bytes).ok()?;
    clean_email(&token.id_token_email?)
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

    fn candidate_dirs(&self, home: &Path) -> Vec<PathBuf> {
        let dir = self.default_dir(home);
        if dir.is_dir() { vec![dir] } else { Vec::new() }
    }

    fn signed_in(&self, home: &Path, _dir: Option<&Path>) -> bool {
        token_file(home).exists()
    }

    fn hint(&self, status: Status, dir_path: &Path, _is_default: bool) -> Option<String> {
        match status {
            Status::Ok => None,
            Status::NotSignedIn => Some("Run agy in a terminal to sign in".into()),
            Status::CliNotFound => Some(cli_not_found_hint(self.executable())),
            Status::DirMissing => Some(dir_missing_hint(dir_path)),
        }
    }

    fn sessions(&self) -> &dyn SessionDriver {
        &sessions::AGY_SESSIONS
    }

    fn quota(&self) -> Option<&dyn crate::quota::QuotaReader> {
        Some(&quota::AGY_QUOTA)
    }

    fn account_email<'a>(&'a self, ctx: AgentCtx<'a>) -> BoxFuture<'a, Option<String>> {
        let file = token_file(&ctx.env.home);
        Box::pin(async move {
            tokio::task::spawn_blocking(move || email_in(&file))
                .await
                .ok()
                .flatten()
        })
    }
}
