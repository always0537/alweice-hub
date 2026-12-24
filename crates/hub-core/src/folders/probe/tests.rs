use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hub_platform::testing::{CliScript, write_failing_cli, write_recording_cli};

use super::*;

/// The machine's git (CI has one).
pub(crate) fn git() -> PathBuf {
    hub_platform::find_executable("git", std::env::var_os("PATH").as_deref())
        .unwrap_or_else(|| panic!("git is not on PATH"))
}

/// Runs git with `args` (no repo settings of the machine's needed) and returns its first line
/// of output; fails the test when git fails.
pub(crate) fn sh(args: &[&str]) -> String {
    let mut cmd = std::process::Command::new(git());
    cmd.args(args);
    for var in CLEARED_VARS {
        cmd.env_remove(var);
    }
    let out = cmd.output().unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .to_string()
}

/// `probe` with the machine's git, asked again when it took too long: on a busy machine it can
/// miss the limit, which `probe_gives_up_after_5_seconds` tests with a fake one.
async fn probe_git(cwd: &Path) -> Probe {
    let git = git();
    for _ in 0..4 {
        let found = probe(Some(&git), cwd).await;
        if found != Probe::Unreadable(GIT_TIMED_OUT.into()) {
            return found;
        }
    }
    probe(Some(&git), cwd).await
}

fn s(path: &Path) -> &str {
    path.to_str().unwrap()
}

/// `git init -b main <dir>`.
pub(crate) fn init(dir: &Path) {
    sh(&["init", "-q", "-b", "main", s(dir)]);
}

/// An empty commit in `dir`.
pub(crate) fn commit(dir: &Path) {
    sh(&[
        "-C",
        s(dir),
        "-c",
        "user.name=test",
        "-c",
        "user.email=test@example.invalid",
        "-c",
        "commit.gpgsign=false",
        "commit",
        "-q",
        "--no-verify",
        "--allow-empty",
        "-m",
        "init",
    ]);
}

/// A repo with one commit at `dir`.
pub(crate) fn repo(dir: &Path) {
    init(dir);
    commit(dir);
}

/// `git -C <main> worktree add <path> -b <branch>`.
pub(crate) fn worktree(main: &Path, path: &Path, branch: &str) {
    sh(&[
        "-C",
        s(main),
        "worktree",
        "add",
        "-q",
        s(path),
        "-b",
        branch,
    ]);
}

async fn repo_probe(cwd: &Path) -> RepoProbe {
    match probe_git(cwd).await {
        Probe::Repo(p) => *p,
        other => panic!("{}: {other:?}", cwd.display()),
    }
}

/// A repo `r` with a commit, its folder `web`, and its worktree `wt` on `feat-x`.
fn main_and_worktree(tmp: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let (r, wt) = (tmp.join("r"), tmp.join("wt"));
    repo(&r);
    std::fs::create_dir(r.join("web")).unwrap();
    worktree(&r, &wt, "feat-x");
    (r.clone(), r.join("web"), wt)
}

#[tokio::test]
async fn main_subfolder_and_worktree() {
    let tmp = tempfile::tempdir().unwrap();
    let (r, web, wt) = main_and_worktree(tmp.path());

    let main = repo_probe(&r).await;
    assert_eq!(main.kind, FolderKind::Main);
    assert_eq!(main.subpath, None);
    assert_eq!(main.branch.as_deref(), Some("main"));
    assert_eq!(main.head, None);
    assert_eq!(main.repo.name, "r");

    let sub = repo_probe(&web).await;
    assert_eq!(sub.kind, FolderKind::Main);
    assert_eq!(sub.subpath.as_deref(), Some("web"));
    assert_eq!(sub.branch.as_deref(), Some("main"));
    assert_eq!(sub.repo, main.repo);

    let linked = repo_probe(&wt).await;
    assert_eq!(linked.kind, FolderKind::Worktree);
    assert_eq!(linked.subpath, None);
    assert_eq!(linked.branch.as_deref(), Some("feat-x"));
    assert_eq!(linked.head, None);
    assert_eq!(linked.repo.key, main.repo.key);
    assert_eq!(linked.repo.name, "r");
    assert_eq!(linked.repo.root, main.repo.root);
    assert_ne!(
        hub_platform::dir_key(&linked.git_dir),
        hub_platform::dir_key(&main.git_dir)
    );
}

#[tokio::test]
async fn detached_and_empty() {
    let tmp = tempfile::tempdir().unwrap();
    let (_, _, wt) = main_and_worktree(tmp.path());
    sh(&["-C", s(&wt), "checkout", "-q", "--detach"]);
    let detached = repo_probe(&wt).await;
    assert_eq!(detached.kind, FolderKind::Worktree);
    assert_eq!(detached.branch, None);
    let head = detached.head.unwrap();
    assert_eq!(head.len(), 7);
    assert_eq!(head, sh(&["-C", s(&wt), "rev-parse", "--short=7", "HEAD"]));

    let e = tmp.path().join("e");
    init(&e);
    let empty = repo_probe(&e).await;
    assert_eq!(empty.kind, FolderKind::Main);
    assert_eq!(empty.branch.as_deref(), Some("main"));
    assert_eq!(empty.head, None);
    assert_eq!(empty.repo.name, "e");
}

#[tokio::test]
async fn bare_submodule_and_nested() {
    let tmp = tempfile::tempdir().unwrap();
    let (r, web, _) = main_and_worktree(tmp.path());
    let main = repo_probe(&r).await;

    // A bare clone and its worktree: absolute paths everywhere.
    let (x, bw) = (tmp.path().join("x.git"), tmp.path().join("bw"));
    sh(&["clone", "-q", "--bare", s(&r), s(&x)]);
    sh(&["-C", s(&x), "worktree", "add", "-q", s(&bw), "main"]);
    let bare = repo_probe(&bw).await;
    assert_eq!(bare.kind, FolderKind::Worktree);
    assert_eq!(bare.repo.name, "x");
    assert_eq!(bare.branch.as_deref(), Some("main"));
    assert_ne!(bare.repo.key, main.repo.key);

    // A submodule is a repo of its own.
    let source = tmp.path().join("source");
    repo(&source);
    sh(&[
        "-C",
        s(&r),
        "-c",
        "protocol.file.allow=always",
        "submodule",
        "add",
        "-q",
        s(&source),
        "sub",
    ]);
    let sub = repo_probe(&r.join("sub")).await;
    assert_eq!(sub.kind, FolderKind::Main);
    assert_eq!(sub.repo.name, "sub");
    assert_eq!(sub.subpath, None);
    assert_ne!(sub.repo.key, main.repo.key);

    // A repo inside another's folder.
    let n = web.join("n");
    init(&n);
    let nested = repo_probe(&n).await;
    assert_eq!(nested.kind, FolderKind::Main);
    assert_eq!(nested.repo.name, "n");
    assert_eq!(nested.subpath, None);
    assert_ne!(nested.repo.key, main.repo.key);
}

#[tokio::test]
async fn plain_and_unreadable() {
    let tmp = tempfile::tempdir().unwrap();
    let plain = tmp.path().join("plain");
    std::fs::create_dir(&plain).unwrap();
    match probe_git(&plain).await {
        Probe::Plain { .. } => {}
        other => panic!("{other:?}"),
    }

    assert_eq!(
        probe(None, &plain).await,
        Probe::Unreadable("git not found".into())
    );

    // A worktree whose main checkout moved away.
    let (r, _, wt) = main_and_worktree(tmp.path());
    std::fs::rename(&r, tmp.path().join("r-moved")).unwrap();
    assert!(wt.join(".git").is_file());
    match probe_git(&wt).await {
        Probe::Unreadable(why) => {
            // The wording differs between git versions ("not a git repository", "gitfile does
            // not point to a valid repository").
            assert!(why.starts_with("fatal:"), "{why}")
        }
        other => panic!("{other:?}"),
    }

    // An empty `.git` folder.
    let p = tmp.path().join("p");
    std::fs::create_dir_all(p.join(".git")).unwrap();
    assert!(matches!(probe_git(&p).await, Probe::Unreadable(_)));

    // git refuses the repo: its first line of errors.
    let bin = tmp.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    // Without PowerShell: on a busy machine it can take seconds to start.
    let fake = write_failing_cli(
        &bin,
        "git",
        "fatal: detected dubious ownership in repository at C:/x",
        128,
    )
    .unwrap();
    assert_eq!(
        probe(Some(&fake), &plain).await,
        Probe::Unreadable("fatal: detected dubious ownership in repository at C:/x".into())
    );
}

#[tokio::test]
async fn probe_is_safe_with_odd_names() {
    let tmp = tempfile::tempdir().unwrap();
    let odd = "a b&%PATH%c";
    let r = tmp.path().join("repo").join(odd);
    std::fs::create_dir_all(&r).unwrap();
    init(&r);
    let found = repo_probe(&r).await;
    assert_eq!(found.kind, FolderKind::Main);
    assert_eq!(found.branch.as_deref(), Some("main"));
    assert_eq!(found.repo.name, odd);

    let plain = tmp.path().join("plain").join(odd);
    std::fs::create_dir_all(&plain).unwrap();
    assert!(matches!(probe_git(&plain).await, Probe::Plain { .. }));
}

#[test]
fn a_silent_failure_gives_the_exit_code() {
    let silent = |code| Finished {
        stdout: Vec::new(),
        stderr: Vec::new(),
        code,
        timed_out: false,
    };
    assert_eq!(
        first_error_line(&silent(Some(3))),
        "git failed (exit code 3)"
    );
    assert_eq!(first_error_line(&silent(None)), "git failed");
}

#[test]
fn git_command_is_fixed() {
    let cwd = Path::new("/some/where");
    let cmd = git_command(Path::new("git"), cwd, &["rev-parse", "--git-dir"]);
    let std = cmd.as_std();
    let envs: Vec<(String, Option<String>)> = std
        .get_envs()
        .map(|(k, v)| {
            (
                k.to_string_lossy().into_owned(),
                v.map(|v| v.to_string_lossy().into_owned()),
            )
        })
        .collect();
    for var in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_COMMON_DIR",
        "GIT_INDEX_FILE",
    ] {
        assert!(
            envs.iter()
                .any(|(k, v)| k.eq_ignore_ascii_case(var) && v.is_none()),
            "{var}: {envs:?}"
        );
    }
    assert!(
        envs.iter()
            .any(|(k, v)| k.eq_ignore_ascii_case("LC_ALL") && v.as_deref() == Some("C")),
        "{envs:?}"
    );
    assert!(
        envs.iter()
            .any(|(k, v)| k.eq_ignore_ascii_case("LANGUAGE") && v.is_none()),
        "{envs:?}"
    );
    let args: Vec<_> = std.get_args().collect();
    assert_eq!(
        args,
        [
            std::ffi::OsStr::new("-C"),
            cwd.as_os_str(),
            "rev-parse".as_ref(),
            "--git-dir".as_ref()
        ]
    );
}

#[tokio::test]
async fn probe_gives_up_after_5_seconds() {
    let tmp = tempfile::tempdir().unwrap();
    let fake = write_recording_cli(
        tmp.path(),
        "git",
        &CliScript {
            stay_after_eof: true,
            ..Default::default()
        },
    )
    .unwrap();
    let started = Instant::now();
    assert_eq!(
        probe(Some(&fake), tmp.path()).await,
        Probe::Unreadable("git did not answer within 5 seconds".into())
    );
    assert!(started.elapsed() < Duration::from_secs(7));
}

#[test]
fn cmd_and_bat_count_as_not_found() {
    for kept in ["git.exe", "git"] {
        let path = PathBuf::from("/bin").join(kept);
        assert_eq!(usable_git(Some(path.clone())), Some(path));
    }
    for batch in ["git.cmd", "git.CMD", "git.bat", "GIT.Bat"] {
        assert_eq!(usable_git(Some(PathBuf::from("/bin").join(batch))), None);
    }
    assert_eq!(usable_git(None), None);
}
