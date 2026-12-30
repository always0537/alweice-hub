use std::path::{Path, PathBuf};
use std::time::Duration;

use hub_mask::mask;
use hub_platform::Finished;

use super::{FolderKind, RepoView};

pub const GIT_TIMEOUT: Duration = Duration::from_secs(5);

const SSH_COMMAND_TIMEOUT: Duration = Duration::from_secs(5 * 60);

pub(crate) const KEEP_BYTES: usize = 64 * 1024;

pub const GIT_NOT_FOUND: &str = "git not found";

pub const GIT_TIMED_OUT: &str = "git did not answer within 5 seconds";

/// What git says after the reason when ssh could not read a repository.
const RIGHTS: &str = "Please make sure you have the correct access rights";
const NOT_READ: &str = "fatal: Could not read from remote repository.";

pub(crate) const CLEARED_VARS: [&str; 4] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_COMMON_DIR",
    "GIT_INDEX_FILE",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Probe {
    Repo(Box<RepoProbe>),
    Plain { dot_git: Vec<bool> },
    Unreadable(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RepoProbe {
    pub kind: FolderKind,
    pub git_dir: PathBuf,
    pub toplevel: PathBuf,
    pub subpath: Option<String>,
    pub branch: Option<String>,
    pub head: Option<String>,
    pub repo: RepoView,
    pub head_file: Option<Vec<u8>>,
    pub dot_git: Vec<bool>,
}

/// A `.cmd` or `.bat` runs through `cmd.exe`, which reads `%` and `&` in the folder's name.
pub fn usable_git(found: Option<PathBuf>) -> Option<PathBuf> {
    let path = found?;
    let batch = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));
    (!batch).then_some(path)
}

pub fn git_to_run(given: Option<&Path>) -> Option<PathBuf> {
    if let Some(git) = given {
        return (!git.as_os_str().is_empty()).then(|| git.to_path_buf());
    }
    usable_git(hub_platform::find_executable(
        "git",
        std::env::var_os("PATH").as_deref(),
    ))
}

/// In English (`LC_ALL=C`), as what git says is read.
pub fn plain_env(cmd: &mut tokio::process::Command) {
    for var in CLEARED_VARS {
        cmd.env_remove(var);
    }
    cmd.env("LC_ALL", "C").env_remove("LANGUAGE");
}

pub fn git_command(git: &Path, cwd: &Path, args: &[&str]) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(git);
    cmd.arg("-C").arg(cwd).args(args);
    plain_env(&mut cmd);
    cmd
}

pub fn ask_nothing(cmd: &mut tokio::process::Command, ssh_is_set: bool) {
    cmd.env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "never")
        // Empty, not removed: without them git asks the program in `core.askPass`.
        .env("GIT_ASKPASS", "")
        .env("SSH_ASKPASS", "")
        .env("SSH_ASKPASS_REQUIRE", "never");
    if !ssh_is_set {
        cmd.env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes");
    }
}

pub async fn ssh_is_set(git: &Path, cwd: &Path) -> Result<bool, String> {
    Ok(has_ssh_variable(|name| std::env::var_os(name).is_some())
        || has_ssh_command(git, cwd).await?)
}

/// With `GIT_SSH` set too: git would take the Hub's `GIT_SSH_COMMAND` over it.
pub fn has_ssh_variable(is_set: impl Fn(&str) -> bool) -> bool {
    ["GIT_SSH_COMMAND", "GIT_SSH"].into_iter().any(is_set)
}

pub async fn has_ssh_command(git: &Path, cwd: &Path) -> Result<bool, String> {
    let cmd = git_command(git, cwd, &["config", "--get", "core.sshCommand"]);
    let found = hub_platform::run_once(cmd, SSH_COMMAND_TIMEOUT, KEEP_BYTES).await;
    let found = found.map_err(|e| mask(&format!("Couldn't run git: {e}")))?;
    // git exits with 1 when there is none.
    Ok(found.code == Some(0))
}

async fn run(git: &Path, cwd: &Path, args: &[&str]) -> Result<Finished, String> {
    let output = hub_platform::run_once(git_command(git, cwd, args), GIT_TIMEOUT, KEEP_BYTES)
        .await
        .map_err(|e| format!("Couldn't run git: {e}"))?;
    if output.timed_out {
        return Err(GIT_TIMED_OUT.to_string());
    }
    Ok(output)
}

pub(crate) fn first_error_line(output: &Finished) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr);
    match stderr.lines().next().map(|l| l.trim_end_matches('\r')) {
        Some(line) if !line.is_empty() => line.to_string(),
        _ => match output.code {
            Some(code) => format!("git failed (exit code {code})"),
            None => "git failed".to_string(),
        },
    }
}

/// After an ssh error git ends with advice that is the same for every reason; advice can follow
/// its other errors too.
pub fn why(stderr: &str) -> Option<&str> {
    let lines: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let is_error = |line: &&str| line.starts_with("error:") || line.starts_with("fatal:");
    let end = lines
        .iter()
        .position(|line| line.starts_with(RIGHTS))
        .or_else(|| Some(lines.iter().position(is_error)? + 1))
        .unwrap_or(lines.len());
    match &lines[..end] {
        [.., reason, last] if *last == NOT_READ => Some(reason),
        [.., last] => Some(last),
        [] => None,
    }
}

pub(crate) fn first_line(output: &Finished) -> String {
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .to_string()
}

/// A `.git` folder without a `HEAD` is empty or still being written by `git init`.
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

pub(crate) fn read_head(git_dir: &Path) -> Option<Vec<u8>> {
    std::fs::read(git_dir.join("HEAD")).ok()
}

fn normalized(line: &str) -> Option<PathBuf> {
    hub_platform::normalize_dir(line, Path::new("/")).ok()
}

pub(super) fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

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

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    tokio::task::spawn_blocking(f).await.ok()
}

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
