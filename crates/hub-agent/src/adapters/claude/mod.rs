//! Claude Code. Another account lives in another folder, picked with `CLAUDE_CONFIG_DIR`.
//!
//! Signed in when the folder has `.credentials.json`, or `.claude.json` has the key
//! `oauthAccount`. The default account's `.claude.json` is in the home folder
//! (`~/.claude.json`), not in `~/.claude/`; another folder has its own inside it.
//!
//! The account's quota is read from Anthropic's usage endpoint with the folder's access token
//! (see `quota.rs`).

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserializer;
use serde::de::{IgnoredAny, MapAccess, Visitor};

use crate::session::SessionDriver;
use crate::{AgentKind, Status, cli_not_found_hint, dir_missing_hint};

mod live;
mod paths;
mod quota;
mod rename;
mod sessions;
mod title;
mod tool_details;
mod tool_title;
mod transcript;

#[cfg(test)]
mod tests;

pub struct Claude;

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

    fn signed_in(&self, home: &Path, dir: Option<&Path>) -> bool {
        let folder = dir.map_or_else(|| self.default_dir(home), Path::to_path_buf);
        if folder.join(CREDENTIALS_FILE).exists() {
            return true;
        }
        let state = match dir {
            None => home.join(STATE_FILE),
            Some(d) => d.join(STATE_FILE),
        };
        has_account_key(&state)
    }

    fn hint(&self, status: Status, dir_path: &Path, is_default: bool) -> Option<String> {
        match status {
            Status::Ok => None,
            Status::NotSignedIn if is_default => Some("Run claude in a terminal to sign in".into()),
            Status::NotSignedIn => Some(format!(
                "Run claude with CLAUDE_CONFIG_DIR={} to sign in",
                dir_path.display()
            )),
            Status::CliNotFound => Some(cli_not_found_hint(self.executable())),
            Status::DirMissing => Some(dir_missing_hint(dir_path)),
        }
    }

    fn sessions(&self) -> &dyn SessionDriver {
        &sessions::CLAUDE_SESSIONS
    }

    fn quota(&self) -> Option<&dyn crate::quota::QuotaReader> {
        Some(&quota::CLAUDE_QUOTA)
    }
}
