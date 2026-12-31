//! The lines go in `info/exclude` also when another rule ignores the file: a `.gitignore` is
//! another one on another branch.
//!
//! The project is someone else's: no command here runs a program the repository names.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use hub_agent_base::plugins::{ProjectProblem, change_file, read_file};
use hub_folders::probe::{GIT_TIMED_OUT, GIT_TIMEOUT, git_command};
use hub_platform::Finished;

/// A list cut short would hide a tracked file.
const KEEP_BYTES: usize = 4 * 1024 * 1024;

const EXCLUDE: &str = "info/exclude";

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

    pub async fn tracked(&self, paths: &BTreeSet<String>) -> Result<BTreeSet<String>, String> {
        // Of a submodule git lists only its own folder, whatever is asked for in it. In any case of
        // the letters: on Windows that is the same file.
        let tops = paths.iter().filter_map(|path| path.split('/').next());
        let tops: BTreeSet<&str> = tops.collect();
        let specs: Vec<String> = tops.iter().map(|top| format!(":(icase){top}")).collect();
        let mut args = vec!["ls-files", "-z", "--"];
        args.extend(specs.iter().map(String::as_str));
        let run = self.run(&args).await?;
        if run.code != Some(0) || run.stdout.len() >= KEEP_BYTES {
            return Err(said("ls-files", &run));
        }
        let key = |path: &str| hub_platform::dir_key(Path::new(path));
        let listed = String::from_utf8_lossy(&run.stdout).into_owned();
        let listed = listed.split('\0').filter(|there| !there.is_empty());
        let listed: Vec<String> = listed.map(key).collect();
        let is_tracked = |path: &&String| {
            let path = key(path);
            listed.iter().any(|there| {
                let is_in = |path: &str, folder: &str| {
                    let rest = path.strip_prefix(folder.trim_end_matches('/'));
                    rest.is_some_and(|rest| rest.starts_with('/'))
                };
                *there == path
                    || is_in(&path, there)
                    || (path.ends_with('/') && is_in(there, &path))
            })
        };
        Ok(paths.iter().filter(is_tracked).cloned().collect())
    }

    /// The worktrees of a repository share it.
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

pub(super) fn line_of(path: &str) -> String {
    format!("/{path}")
}

#[derive(Clone)]
pub struct Exclude(pub(super) PathBuf);

impl Exclude {
    pub fn missing(&self, lines: BTreeSet<String>) -> Result<BTreeSet<String>, ProjectProblem> {
        let text = read_file(&self.0, EXCLUDE)?;
        let is_missing = |line: &String| !text.lines().any(|there| there == line);
        Ok(lines.into_iter().filter(is_missing).collect())
    }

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
