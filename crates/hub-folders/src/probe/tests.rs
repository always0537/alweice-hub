use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hub_platform::testing::{CliScript, write_failing_cli, write_recording_cli};

use super::*;
use crate::testing::{git, init, repo, sh, worktree};

fn s(path: &Path) -> &str {
    path.to_str().unwrap()
}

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

async fn repo_probe(cwd: &Path) -> RepoProbe {
    match probe_git(cwd).await {
        Probe::Repo(p) => *p,
        other => panic!("{}: {other:?}", cwd.display()),
    }
}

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

    let (x, bw) = (tmp.path().join("x.git"), tmp.path().join("bw"));
    sh(&["clone", "-q", "--bare", s(&r), s(&x)]);
    sh(&["-C", s(&x), "worktree", "add", "-q", s(&bw), "main"]);
    let bare = repo_probe(&bw).await;
    assert_eq!(bare.kind, FolderKind::Worktree);
    assert_eq!(bare.repo.name, "x");
    assert_eq!(bare.branch.as_deref(), Some("main"));
    assert_ne!(bare.repo.key, main.repo.key);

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

    let p = tmp.path().join("p");
    std::fs::create_dir_all(p.join(".git")).unwrap();
    assert!(matches!(probe_git(&p).await, Probe::Unreadable(_)));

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

#[test]
fn nobody_is_asked() {
    let env_of = |ssh_is_set| {
        let mut cmd = tokio::process::Command::new("git");
        ask_nothing(&mut cmd, ssh_is_set);
        let text = |v: &std::ffi::OsStr| v.to_str().unwrap().to_string();
        let envs = cmd.as_std().get_envs();
        let envs = envs.map(|(name, value)| (text(name), value.map(text)));
        envs.collect::<std::collections::BTreeMap<_, _>>()
    };
    let mut expected: std::collections::BTreeMap<_, _> = [
        ("GIT_TERMINAL_PROMPT", "0"),
        ("GCM_INTERACTIVE", "never"),
        ("GIT_ASKPASS", ""),
        ("SSH_ASKPASS", ""),
        ("SSH_ASKPASS_REQUIRE", "never"),
    ]
    .map(|(name, value)| (name.to_string(), Some(value.to_string())))
    .into();
    assert_eq!(env_of(true), expected);
    let batch = Some("ssh -o BatchMode=yes".to_string());
    expected.insert("GIT_SSH_COMMAND".to_string(), batch);
    assert_eq!(env_of(false), expected);
}

#[tokio::test]
async fn the_ssh_of_the_user_is_found() {
    for name in ["GIT_SSH_COMMAND", "GIT_SSH"] {
        assert!(has_ssh_variable(|asked| asked == name), "{name}");
    }
    assert!(!has_ssh_variable(|_| false));

    let tmp = tempfile::tempdir().unwrap();
    init(tmp.path());
    sh(&["-C", s(tmp.path()), "config", "core.sshCommand", "my-ssh"]);
    assert_eq!(has_ssh_command(&git(), tmp.path()).await, Ok(true));
    let none = write_failing_cli(tmp.path(), "none", "none", 1).unwrap();
    assert_eq!(has_ssh_command(&none, tmp.path()).await, Ok(false));
}

#[test]
fn the_line_that_says_why() {
    let rights =
        "\nPlease make sure you have the correct access rights\nand the repository exists.\n";
    for (stderr, line) in [
        (
            format!(
                "Cloning into 'x'...\ngit@github.com: Permission denied (publickey).\r\n\
                 fatal: Could not read from remote repository.\n{rights}"
            ),
            Some("git@github.com: Permission denied (publickey)."),
        ),
        (
            format!("ERROR: Repository not found.\n{NOT_READ}\n{rights}"),
            Some("ERROR: Repository not found."),
        ),
        (
            format!("fatal: something else\n{rights}"),
            Some("fatal: something else"),
        ),
        (format!("{NOT_READ}\n{rights}"), Some(NOT_READ)),
        (
            format!("ssh: connect to host x port 22: Connection refused\n{NOT_READ}"),
            Some("ssh: connect to host x port 22: Connection refused"),
        ),
        (
            "Cloning into 'x'...\nfatal: repository 'https://x/y.git/' not found\n\n".to_string(),
            Some("fatal: repository 'https://x/y.git/' not found"),
        ),
        (
            "Cloning into 'x'...\nerror: invalid path 'a:b.txt'\n\
             fatal: unable to checkout working tree\n\
             warning: Clone succeeded, but checkout failed.\n\
             You can inspect what was checked out with 'git status'\n\
             and retry with 'git restore --source=HEAD :/'\n\n"
                .to_string(),
            Some("error: invalid path 'a:b.txt'"),
        ),
        (
            "warning: one\nsomething else\n".to_string(),
            Some("something else"),
        ),
        (rights.to_string(), None),
        (" \n\n".to_string(), None),
    ] {
        assert_eq!(why(&stderr), line, "{stderr}");
    }
}
