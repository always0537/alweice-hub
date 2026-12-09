//! Antigravity CLI (`agy`). Only its default folder, `~/.gemini`: `agy` has no way to point at
//! another folder, so a terminal taking over a conversation could not reach the same account.
//!
//! Signed in when `~/.gemini/antigravity-cli/antigravity-oauth-token` exists.
//! (`~/.gemini/oauth_creds.json` belongs to Gemini CLI and says nothing about agy.) This check
//! comes from the file's name and modification time; it was not tested by signing out and in.

use std::path::{Path, PathBuf};

use crate::session::SessionDriver;
use crate::{AgentKind, Status, cli_not_found_hint, dir_missing_hint};

mod acp;
mod rfc3339;
// The session driver is put together in a later step.
#[cfg_attr(not(test), allow(dead_code))]
mod sessions;

#[cfg(test)]
mod tests;

pub struct Agy;

const DIR_NAME: &str = ".gemini";
const TOKEN_FILE: [&str; 2] = ["antigravity-cli", "antigravity-oauth-token"];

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
        TOKEN_FILE
            .iter()
            .fold(self.default_dir(home), |p, part| p.join(part))
            .exists()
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
        &crate::session::UNSUPPORTED
    }
}
