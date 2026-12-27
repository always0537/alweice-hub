//! Keeping what the Hub writes to a project out of Git: a file the team tracks is not touched, and
//! one the Hub makes is hidden by a line in the repository's own `info/exclude`, which nobody else
//! gets, never in `.gitignore`.
//!
//! The project is someone else's: no command here runs a program the repository names.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use hub_agent::plugins::{ProjectProblem, change_file};
use hub_platform::Finished;

use crate::folders::probe::{GIT_TIMED_OUT, GIT_TIMEOUT, git_command};

/// Bytes kept of what git prints. A list cut short would hide a tracked file.
const KEEP_BYTES: usize = 4 * 1024 * 1024;

const EXCLUDE: &str = "info/exclude";

/// The main checkout of a repository. Paths are relative to it, with `/`; a folder's ends in one.
/// Poll what asks git on a Tokio worker.
#[derive(Clone, Copy)]
pub(super) struct Repo<'a> {
    pub git: &'a Path,
    pub root: &'a Path,
}

impl Repo<'_> {
    async fn run(&self, args: &[&str]) -> Result<Finished, String> {
        let args = [&["-c", "core.fsmonitor=false"], args].concat();
        let cmd = git_command(self.git, self.root, &args);
        let run = hub_platform::run_once(cmd, GIT_TIMEOUT, KEEP_BYTES).await;
        let run = run.map_err(|e| format!("couldn't run git: {e}"))?;
        match run.timed_out {
            true => Err(GIT_TIMED_OUT.to_string()),
            false => Ok(run),
        }
    }

    /// Those of `paths` that Git tracks, or tracks anything in.
    pub async fn tracked(&self, paths: &BTreeSet<String>) -> Result<BTreeSet<String>, String> {
        // In any case of its letters: on Windows that is the same file.
        let specs: Vec<String> = paths.iter().map(|p| format!(":(icase){p}")).collect();
        let mut args = vec!["ls-files", "-z", "--"];
        args.extend(specs.iter().map(String::as_str));
        let run = self.run(&args).await?;
        if run.code != Some(0) || run.stdout.len() >= KEEP_BYTES {
            return Err(said("ls-files", &run));
        }
        let key = |path: &str| hub_platform::dir_key(Path::new(path));
        let listed = String::from_utf8_lossy(&run.stdout).into_owned();
        let listed: Vec<String> = listed.split('\0').map(key).collect();
        let is_tracked = |path: &&String| {
            let path = key(path);
            listed.iter().any(|there| match path.ends_with('/') {
                true => there.starts_with(&path),
                false => *there == path,
            })
        };
        Ok(paths.iter().filter(is_tracked).cloned().collect())
    }

    /// Whether Git leaves `path` out, whichever file says so.
    pub async fn is_ignored(&self, path: &str) -> Result<bool, String> {
        let run = self.run(&["check-ignore", "-q", "--", path]).await?;
        match run.code {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => Err(said("check-ignore", &run)),
        }
    }

    /// The file for what only this copy of the repository ignores; its worktrees share it.
    pub async fn exclude(&self) -> Result<Exclude, String> {
        let args = ["rev-parse", "--path-format=absolute", "--git-path", EXCLUDE];
        let run = self.run(&args).await?;
        let path = String::from_utf8_lossy(&run.stdout).trim_end().to_string();
        let git_dir = Path::new(&path).parent().and_then(Path::parent);
        match git_dir.filter(|_| run.code == Some(0) && path.ends_with(EXCLUDE)) {
            Some(git_dir) => Ok(Exclude(git_dir.to_path_buf())),
            None => Err(said("rev-parse", &run)),
        }
    }
}

fn said(command: &str, run: &Finished) -> String {
    let stderr = String::from_utf8_lossy(&run.stderr);
    let line = stderr.lines().next().unwrap_or("no reason given");
    format!("git {command} failed: {line}")
}

/// The line that hides `path`.
pub(super) fn line_of(path: &str) -> String {
    format!("/{path}")
}

/// `info/exclude` in this Git folder.
#[derive(Clone)]
pub(super) struct Exclude(PathBuf);

impl Exclude {
    /// Adds the lines `add` and takes one of each of `take` out. The others stay as they are.
    /// `work` is a folder of the Hub's. Blocks.
    pub fn change(
        &self,
        add: &BTreeSet<String>,
        take: &BTreeSet<String>,
        work: &Path,
    ) -> Result<(), ProjectProblem> {
        if add.is_empty() && take.is_empty() {
            return Ok(());
        }
        change_file(&self.0, EXCLUDE, work, &|text| {
            let mut lines: Vec<&str> = text.split_inclusive('\n').collect();
            for gone in take {
                let is_it = |line: &&str| line.trim_end_matches(['\r', '\n']) == gone;
                if let Some(at) = lines.iter().rposition(is_it) {
                    lines.remove(at);
                }
            }
            let mut text = lines.concat();
            for line in add {
                if !text.is_empty() && !text.ends_with('\n') {
                    text.push('\n');
                }
                text += line;
                text.push('\n');
            }
            text
        })
    }
}

#[cfg(test)]
mod tests;
