//! Asking git about one folder (DESIGN-10 I4). Only `rev-parse` and `symbolic-ref` run, with
//! fixed arguments; the folder goes in through `-C` only. Each run is in a process group of
//! its own and is killed, with everything it started, after [`GIT_TIMEOUT`].

use std::path::{Path, PathBuf};
use std::time::Duration;

use hub_platform::Finished;

use super::{FolderKind, RepoView};

/// How long one git run may take.
pub const GIT_TIMEOUT: Duration = Duration::from_secs(5);

/// Bytes kept of what one git run prints to stdout and to stderr each.
const KEEP_BYTES: usize = 64 * 1024;

/// The reason given when there is no git to run.
pub const GIT_NOT_FOUND: &str = "git not found";

/// The reason given when a git run takes longer than [`GIT_TIMEOUT`].
pub const GIT_TIMED_OUT: &str = "git did not answer within 5 seconds";

/// The variables that would point git somewhere other than the folder asked about.
pub(crate) const CLEARED_VARS: [&str; 4] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_COMMON_DIR",
    "GIT_INDEX_FILE",
];

/// What git said about a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Probe {
    Repo(Box<RepoProbe>),
    /// Not in any repo.
    Plain {
        /// Whether each folder from the folder itself up to the root holds a `.git` git could use (see [`dot_git_above`]).
        dot_git: Vec<bool>,
    },
    /// git could not be read; the reason (git's first line of errors, or one of ours).
    Unreadable(String),
}

/// A folder in a repo's work tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RepoProbe {
    /// `Main` or `Worktree`.
    pub kind: FolderKind,
    /// This work tree's own git folder (a worktree's is under the common one), normalized.
    pub git_dir: PathBuf,
    /// The root of the work tree, normalized.
    pub toplevel: PathBuf,
    pub subpath: Option<String>,
    pub branch: Option<String>,
    pub head: Option<String>,
    pub repo: RepoView,
    /// What `<git_dir>/HEAD` held before the branch was asked; `None` when it could not be
    /// read.
    pub head_file: Option<Vec<u8>>,
    /// Whether each folder from the folder itself up to the root holds a `.git` git could use (see [`dot_git_above`]).
    pub dot_git: Vec<bool>,
}

/// The git to run: `found` unless it is a `.cmd` or `.bat` (case does not matter), which would
/// run through `cmd.exe` and have it read `%` and `&` in the folder's name.
pub fn usable_git(found: Option<PathBuf>) -> Option<PathBuf> {
    let path = found?;
    let batch = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));
    (!batch).then_some(path)
}

/// The git to run: the one a test `given`, where an empty path is as if there were none, else the
/// [`usable_git`] on the process's PATH.
pub fn git_to_run(given: Option<&Path>) -> Option<PathBuf> {
    if let Some(git) = given {
        return (!git.as_os_str().is_empty()).then(|| git.to_path_buf());
    }
    usable_git(hub_platform::find_executable(
        "git",
        std::env::var_os("PATH").as_deref(),
    ))
}

/// Removes the variables that would redirect git, and has its messages in English
/// (`LC_ALL=C`): what it says is read.
pub fn plain_env(cmd: &mut tokio::process::Command) {
    for var in CLEARED_VARS {
        cmd.env_remove(var);
    }
    cmd.env("LC_ALL", "C").env_remove("LANGUAGE");
}

/// `git -C <cwd> <args>` in a [`plain_env`].
pub fn git_command(git: &Path, cwd: &Path, args: &[&str]) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(git);
    cmd.arg("-C").arg(cwd).args(args);
    plain_env(&mut cmd);
    cmd
}

/// Runs git once and waits up to [`GIT_TIMEOUT`] for it; `Err` holds the reason it could not
/// be read.
async fn run(git: &Path, cwd: &Path, args: &[&str]) -> Result<Finished, String> {
    let output = hub_platform::run_once(git_command(git, cwd, args), GIT_TIMEOUT, KEEP_BYTES)
        .await
        .map_err(|e| format!("Couldn't run git: {e}"))?;
    if output.timed_out {
        return Err(GIT_TIMED_OUT.to_string());
    }
    Ok(output)
}

/// The first line of git's errors, without its line end; a stand-in when it printed none.
fn first_error_line(output: &Finished) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr);
    match stderr.lines().next().map(|l| l.trim_end_matches('\r')) {
        Some(line) if !line.is_empty() => line.to_string(),
        _ => match output.code {
            Some(code) => format!("git failed (exit code {code})"),
            None => "git failed".to_string(),
        },
    }
}

/// The first line of git's output, without white space around it.
fn first_line(output: &Finished) -> String {
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .to_string()
}

/// Whether each folder from `cwd` up to the root holds a `.git` git could use: a file (a
/// worktree's or a submodule's), or a folder with a `HEAD` in it. A folder without one (left
/// empty, or caught while `git init` is still writing it) does not count yet, so it shows as
/// a change once it becomes a repo.
pub(crate) fn dot_git_above(cwd: &Path) -> Vec<bool> {
    cwd.ancestors()
        .map(|dir| {
            let dot_git = dir.join(".git");
            match std::fs::symlink_metadata(&dot_git) {
                Ok(meta) if meta.is_dir() => dot_git.join("HEAD").is_file(),
                Ok(_) => true,
                Err(_) => false,
            }
        })
        .collect()
}

/// What `<git_dir>/HEAD` holds; `None` when it cannot be read.
pub(crate) fn read_head(git_dir: &Path) -> Option<Vec<u8>> {
    std::fs::read(git_dir.join("HEAD")).ok()
}

/// A path git printed, in the one spelling of this OS.
fn normalized(line: &str) -> Option<PathBuf> {
    // `home` only matters for `~`, which git never prints.
    hub_platform::normalize_dir(line, Path::new("/")).ok()
}

/// The name of a path's last part; the whole path when it has none (`D:\`).
pub(super) fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

/// The repo of a work tree: its key from the common git folder, its name and its root (the
/// main checkout, or a bare repo's folder).
fn repo_of(kind: FolderKind, common: &Path, toplevel: &Path) -> RepoView {
    let (name, root) = if kind == FolderKind::Main {
        (file_name(toplevel), toplevel.to_path_buf())
    } else if common.file_name().is_some_and(|n| n == ".git") {
        let root = common.parent().unwrap_or(common).to_path_buf();
        (file_name(&root), root)
    } else {
        let name = file_name(common);
        let name = name.strip_suffix(".git").unwrap_or(&name).to_string();
        (name, common.to_path_buf())
    };
    RepoView {
        key: hub_platform::dir_key(common),
        name,
        root: root.to_string_lossy().into_owned(),
    }
}

/// Runs `f` on a blocking thread (it touches the file system).
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    tokio::task::spawn_blocking(f).await.ok()
}

/// What `cwd` is, as git sees it. `git: None` is [`GIT_NOT_FOUND`].
pub(crate) async fn probe(git: Option<&Path>, cwd: &Path) -> Probe {
    let Some(git) = git else {
        return Probe::Unreadable(GIT_NOT_FOUND.to_string());
    };
    let unexpected = || Probe::Unreadable("Unexpected output from git rev-parse".to_string());
    let args = [
        "rev-parse",
        "--path-format=absolute",
        "--git-dir",
        "--git-common-dir",
        "--show-toplevel",
        "--show-prefix",
    ];
    let output = match run(git, cwd, &args).await {
        Ok(output) => output,
        Err(why) => return Probe::Unreadable(why),
    };
    let owned = cwd.to_path_buf();
    if output.code != Some(0) {
        let why = first_error_line(&output);
        if !why.contains("not a git repository") {
            return Probe::Unreadable(why);
        }
        let Some((has_dot_git, dot_git)) = blocking(move || {
            let has = std::fs::symlink_metadata(owned.join(".git")).is_ok();
            (has, dot_git_above(&owned))
        })
        .await
        else {
            return Probe::Unreadable(why);
        };
        // A worktree whose main checkout is gone still has its `.git` file.
        return if has_dot_git {
            Probe::Unreadable(why)
        } else {
            Probe::Plain { dot_git }
        };
    }
    // Split before trimming: at the root the last line (the prefix) is empty.
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let lines: Vec<&str> = stdout.lines().collect();
    if lines.len() < 4 {
        return unexpected();
    }
    let (Some(git_dir), Some(common), Some(toplevel)) = (
        normalized(lines[0].trim()),
        normalized(lines[1].trim()),
        normalized(lines[2].trim()),
    ) else {
        return unexpected();
    };
    let prefix = lines[3].trim().trim_end_matches('/');
    let subpath = (!prefix.is_empty()).then(|| prefix.to_string());
    let kind = if hub_platform::dir_key(&git_dir) == hub_platform::dir_key(&common) {
        FolderKind::Main
    } else {
        FolderKind::Worktree
    };
    // Read before the branch is asked: a change after this is seen by the next look.
    let at = git_dir.clone();
    let (head_file, dot_git) = blocking(move || (read_head(&at), dot_git_above(&owned)))
        .await
        .unwrap_or((None, Vec::new()));

    let output = match run(git, cwd, &["symbolic-ref", "-q", "--short", "HEAD"]).await {
        Ok(output) => output,
        Err(why) => return Probe::Unreadable(why),
    };
    let (branch, head) = if output.code == Some(0) {
        (Some(first_line(&output)), None)
    } else if output.code == Some(1) {
        // Detached: the commit instead.
        let output = match run(git, cwd, &["rev-parse", "--short=7", "HEAD"]).await {
            Ok(output) => output,
            Err(why) => return Probe::Unreadable(why),
        };
        if output.code != Some(0) {
            return Probe::Unreadable(first_error_line(&output));
        }
        (None, Some(first_line(&output)))
    } else {
        return Probe::Unreadable(first_error_line(&output));
    };
    Probe::Repo(Box::new(RepoProbe {
        kind,
        repo: repo_of(kind, &common, &toplevel),
        git_dir,
        toplevel,
        subpath,
        branch,
        head,
        head_file,
        dot_git,
    }))
}

#[cfg(test)]
mod tests;
