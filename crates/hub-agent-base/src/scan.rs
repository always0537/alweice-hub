//! "Scan": which agent CLIs this machine has, their versions, and folders that could be
//! registered. Nothing found here is registered.

use std::path::Path;
use std::time::Duration;

use serde::Serialize;

use crate::{AgentEnv, AgentKind, Kinds};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FoundCli {
    pub kind: &'static str,
    pub kind_name: &'static str,
    pub path: String,
    /// `None` when `--version` failed or took too long.
    pub version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    pub kind: &'static str,
    /// `None` for the kind's default folder.
    pub dir: Option<String>,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ScanResult {
    pub clis: Vec<FoundCli>,
    pub candidates: Vec<Candidate>,
}

/// The version in the first line of `--version`: the first `\d+(\.\d+)+`
/// (`2.1.337 (Claude Code)` → `2.1.337`), otherwise the whole line trimmed.
pub fn version_from_line(line: &str) -> String {
    let b = line.as_bytes();
    let digits = |mut i: usize| {
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        i
    };
    for start in 0..b.len() {
        if !b[start].is_ascii_digit() {
            continue;
        }
        let mut end = digits(start);
        let mut groups = 0;
        while end + 1 < b.len() && b[end] == b'.' && b[end + 1].is_ascii_digit() {
            end = digits(end + 1);
            groups += 1;
        }
        if groups > 0 {
            return line[start..end].to_string();
        }
    }
    line.trim().to_string()
}

/// `~/<path>` (always with `/`; only for showing) for a folder under `home`, otherwise the path.
fn label_of(dir: &Path, home: &Path) -> String {
    match dir.strip_prefix(home) {
        Ok(rest) if !rest.as_os_str().is_empty() => {
            let parts: Vec<String> = rest
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect();
            format!("~/{}", parts.join("/"))
        }
        Ok(_) => "~".to_string(),
        Err(_) => dir.display().to_string(),
    }
}

/// Every kind's existing candidate folders, sorted by kind, then label.
pub fn candidates(home: &Path, kinds: &Kinds) -> Vec<Candidate> {
    let mut out = Vec::new();
    for kind in kinds.iter() {
        let default_key = hub_platform::dir_key(&kind.default_dir(home));
        for dir in kind.candidate_dirs(home) {
            let is_default = hub_platform::dir_key(&dir) == default_key;
            let mut label = label_of(&dir, home);
            if is_default {
                label.push_str(" (default)");
            }
            out.push(Candidate {
                kind: kind.kind(),
                dir: (!is_default).then(|| dir.display().to_string()),
                label,
            });
        }
    }
    out.sort_by(|a, b| (a.kind, &a.label).cmp(&(b.kind, &b.label)));
    out
}

fn found_cli(kind: &dyn AgentKind, env: &AgentEnv, timeout: Duration) -> Option<FoundCli> {
    let path = env.find_cli(kind)?;
    let version = hub_platform::run_version(&path, timeout).map(|line| version_from_line(&line));
    Some(FoundCli {
        kind: kind.kind(),
        kind_name: kind.kind_name(),
        path: path.display().to_string(),
        version,
    })
}

/// Looks for every kind's CLI and runs their `--version` at the same time, each limited to
/// `timeout`. Candidate folders are listed whether or not the CLI was found.
pub fn scan(env: &AgentEnv, timeout: Duration, kinds: &Kinds) -> ScanResult {
    let clis = std::thread::scope(|s| {
        let handles: Vec<_> = kinds
            .iter()
            .map(|kind| s.spawn(move || found_cli(kind, env, timeout)))
            .collect();
        handles
            .into_iter()
            .filter_map(|h| h.join().ok().flatten())
            .collect()
    });
    ScanResult {
        clis,
        candidates: candidates(&env.home, kinds),
    }
}
