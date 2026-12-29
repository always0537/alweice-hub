//! Downloading a repository someone else wrote, or asking it for its newest commit, with the user's
//! own git: over https or ssh only, without running a hook, without asking for a password and
//! without its submodules. Nothing here logs: the caller must not either, as a message can hold the
//! address.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use hub_agent_base::quota::mask;
use hub_base::ids::new_hex_id;
use hub_folders::probe::plain_env;
use hub_platform::{Finished, run_once};
use tokio::process::Command;

use super::market::Rev;

/// How long one run of git may take. Only for a caller without a limit of its own: a job ends
/// before this.
const LIMIT: Duration = Duration::from_secs(5 * 60);

/// Bytes kept of what one run of git prints to stdout and to stderr each.
const KEEP: usize = 64 * 1024;

/// Tests download from repositories on this machine.
const ALLOW_FILE: bool = cfg!(any(test, feature = "test-hooks"));

/// What git says after the reason when ssh could not read a repository.
const RIGHTS: &str = "Please make sure you have the correct access rights";
const NOT_READ: &str = "fatal: Could not read from remote repository.";

/// What git says of `HEAD` in a repository without commits, which it does download.
const NO_HEAD: &str = "ambiguous argument 'HEAD'";

/// Downloads the repository at `url`, an [`super::address::Address::url`], into the new folder
/// `dir`: one commit, `rev` or the newest of the default branch. Returns the commit's id, or why
/// it failed, masked; `dir` can then be there half done.
///
/// `work` is a folder that is there; git runs in it, and an empty folder for its hooks is made
/// in it and removed again. Poll this on a Tokio worker (see [`run_once`]); dropping it ends git.
pub async fn download(
    git: &Path,
    url: &str,
    rev: Option<&Rev>,
    dir: &Path,
    work: &Path,
) -> Result<String, String> {
    let ssh_is_set = ssh_is_set(git, work).await?;
    let hooks = NoHooks::new(work)?;
    let download = Download {
        git,
        url,
        rev,
        dir,
        work,
        hooks: &hooks.0,
        ssh_is_set,
    };
    for cmd in download.commands() {
        run(cmd, LIMIT).await?;
    }
    let head = run(download.command(dir, &["rev-parse", "HEAD"]), LIMIT)
        .await
        .map_err(|said| match said.contains(NO_HEAD) {
            true => "This repository has no commits.".to_string(),
            false => said,
        })?;
    Ok(String::from_utf8_lossy(&head.stdout).trim().to_string())
}

/// The commit [`download`] would get now from the repository at `url`, without downloading it;
/// `None` when the repository has nothing by the name `rev`, or no commits, or says something that
/// makes no sense. A commit id is its own answer. The rest is as for [`download`].
pub async fn newest(
    git: &Path,
    url: &str,
    rev: Option<&Rev>,
    work: &Path,
) -> Result<Option<String>, String> {
    let names = match rev {
        None => vec!["HEAD".to_string()],
        // In the order `clone --branch` takes them. `^{}` is the commit of a tag with a message,
        // whose own line has the id of the tag.
        Some(Rev::Ref(name)) => vec![
            format!("refs/heads/{name}"),
            format!("refs/tags/{name}^{{}}"),
            format!("refs/tags/{name}"),
        ],
        Some(Rev::Sha(sha)) => return Ok(Some(sha.clone())),
    };
    let ssh_is_set = ssh_is_set(git, work).await?;
    let hooks = NoHooks::new(work)?;
    let question = question(git, &hooks.0, ssh_is_set, work, url, &names);
    let said = run(question, LIMIT).await?;
    Ok(commit_of(&String::from_utf8_lossy(&said.stdout), &names))
}

fn question(
    git: &Path,
    hooks: &Path,
    ssh_is_set: bool,
    work: &Path,
    url: &str,
    names: &[String],
) -> Command {
    let mut args = vec!["ls-remote", "--", url];
    args.extend(names.iter().map(String::as_str));
    limited(git, hooks, ssh_is_set, work, &args)
}

/// The commit of the first of `names` that `ls-remote` listed. By the whole name: git also lists
/// what only ends in one of them.
fn commit_of(listed: &str, names: &[String]) -> Option<String> {
    let lines = listed.lines().filter_map(|line| line.split_once('\t'));
    let lines: Vec<(&str, &str)> = lines.collect();
    let line_of = |name: &String| lines.iter().find(|(_, listed)| listed == name);
    let (commit, _) = names.iter().find_map(line_of)?;
    let is_hex = |b: u8| matches!(b, b'0'..=b'9' | b'a'..=b'f');
    let is_id = matches!(commit.len(), 40 | 64) && commit.bytes().all(is_hex);
    is_id.then(|| commit.to_string())
}

/// Whether the user has set how git runs ssh.
async fn ssh_is_set(git: &Path, work: &Path) -> Result<bool, String> {
    Ok(has_ssh_variable(|name| std::env::var_os(name).is_some())
        || has_ssh_command(git, work).await?)
}

/// Whether a variable of the user's says how git runs ssh. `GIT_SSH` too: git would take the
/// Hub's `GIT_SSH_COMMAND` over it.
fn has_ssh_variable(is_set: impl Fn(&str) -> bool) -> bool {
    ["GIT_SSH_COMMAND", "GIT_SSH"].into_iter().any(is_set)
}

/// Whether the user's git settings say how ssh is run.
async fn has_ssh_command(git: &Path, cwd: &Path) -> Result<bool, String> {
    let mut cmd = plain(git, cwd);
    cmd.args(["config", "--get", "core.sshCommand"]);
    let found = run_once(cmd, LIMIT, KEEP).await.map_err(not_started)?;
    // 1 when there is none.
    Ok(found.code == Some(0))
}

/// An empty folder for `core.hooksPath`, deleted when dropped.
struct NoHooks(PathBuf);

impl NoHooks {
    fn new(work: &Path) -> Result<NoHooks, String> {
        let dir = work.join(format!("no-hooks-{}", new_hex_id()));
        fs::create_dir(&dir).map_err(|e| mask(&format!("cannot make a folder: {e}")))?;
        Ok(NoHooks(dir))
    }
}

impl Drop for NoHooks {
    fn drop(&mut self) {
        let _ = fs::remove_dir(&self.0);
    }
}

struct Download<'a> {
    git: &'a Path,
    url: &'a str,
    rev: Option<&'a Rev>,
    dir: &'a Path,
    work: &'a Path,
    hooks: &'a Path,
    /// The user has set how git runs ssh, which is then left alone.
    ssh_is_set: bool,
}

impl Download<'_> {
    /// What downloads the commit, in order.
    fn commands(&self) -> Vec<Command> {
        let into = |mut cmd: Command| {
            cmd.arg(self.dir);
            cmd
        };
        if let Some(Rev::Sha(sha)) = self.rev {
            // `clone` takes no commit id.
            return vec![
                into(self.command(self.work, &["init"])),
                self.command(self.dir, &["fetch", "--depth", "1", "--", self.url, sha]),
                self.command(self.dir, &["checkout", "--detach", "FETCH_HEAD"]),
            ];
        }
        let mut args = vec!["clone", "--depth", "1", "--no-tags", "--single-branch"];
        let branch = match self.rev {
            Some(Rev::Ref(name)) => Some(format!("--branch={name}")),
            _ => None,
        };
        args.extend(branch.as_deref());
        args.extend(["--", self.url]);
        vec![into(self.command(self.work, &args))]
    }

    fn command(&self, cwd: &Path, args: &[&str]) -> Command {
        limited(self.git, self.hooks, self.ssh_is_set, cwd, args)
    }
}

/// `git` with `args` in `cwd`, kept from everything that someone else's repository must not get it
/// to do. `hooks` is an empty folder; with `ssh_is_set` how git runs ssh is left alone.
fn limited(git: &Path, hooks: &Path, ssh_is_set: bool, cwd: &Path, args: &[&str]) -> Command {
    let mut cmd = plain(git, cwd);
    let mut hooks_path = std::ffi::OsString::from("core.hooksPath=");
    hooks_path.push(hooks);
    cmd.arg("-c").arg(hooks_path);
    for setting in [
        "core.autocrlf=false",
        "core.longpaths=true",
        "protocol.allow=never",
        "protocol.https.allow=always",
        "protocol.ssh.allow=always",
    ] {
        cmd.args(["-c", setting]);
    }
    if ALLOW_FILE {
        cmd.args(["-c", "protocol.file.allow=always"]);
    }
    cmd.args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "never")
        // Empty, not removed: without them git asks the program in `core.askPass`.
        .env("GIT_ASKPASS", "")
        .env("SSH_ASKPASS", "")
        .env("SSH_ASKPASS_REQUIRE", "never")
        .env("GIT_LFS_SKIP_SMUDGE", "1");
    if !ssh_is_set {
        cmd.env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes");
    }
    cmd
}

/// `git` in `cwd`, in a [`plain_env`].
fn plain(git: &Path, cwd: &Path) -> Command {
    let mut cmd = Command::new(git);
    cmd.current_dir(cwd);
    plain_env(&mut cmd);
    cmd
}

/// Runs git to its end; an exit code other than 0 is an error too.
async fn run(cmd: Command, limit: Duration) -> Result<Finished, String> {
    let done = run_once(cmd, limit, KEEP).await.map_err(not_started)?;
    if done.timed_out {
        return Err("git took too long".to_string());
    }
    if done.code == Some(0) {
        return Ok(done);
    }
    let said = why(&String::from_utf8_lossy(&done.stderr)).map(mask);
    Err(said
        .filter(|said| !said.is_empty())
        .unwrap_or_else(|| match done.code {
            Some(code) => format!("git failed (exit code {code})"),
            None => "git failed".to_string(),
        }))
}

fn not_started(e: std::io::Error) -> String {
    mask(&format!("Couldn't run git: {e}"))
}

/// The line of git's errors that says what went wrong. When ssh could not read the repository
/// that is the last one before the advice, which is the same for every reason; otherwise the
/// first that git calls an error, as advice can follow it, or else the last one.
fn why(stderr: &str) -> Option<&str> {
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

#[cfg(test)]
mod tests;
