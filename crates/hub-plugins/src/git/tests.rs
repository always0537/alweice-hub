use std::time::Instant;

use hub_folders::testing::{git, init, sh};
use hub_platform::testing::{
    CliScript, Recording, read_recording, write_failing_cli, write_recording_cli,
};

use super::*;

fn s(path: &Path) -> &str {
    path.to_str().unwrap()
}

fn url_of(repo: &Path) -> String {
    let path = s(repo).replace('\\', "/");
    format!("file:///{}", path.trim_start_matches('/'))
}

/// Commits all there is in `repo`; the commit's id.
fn commit_all(repo: &Path, message: &str) -> String {
    sh(&["-C", s(repo), "add", "--all"]);
    sh(&[
        "-C",
        s(repo),
        "-c",
        "user.name=test",
        "-c",
        "user.email=test@example.invalid",
        "-c",
        "commit.gpgsign=false",
        "commit",
        "-q",
        "--no-verify",
        "-m",
        message,
    ]);
    sh(&["-C", s(repo), "rev-parse", "HEAD"])
}

fn args(cmd: &Command) -> Vec<String> {
    let text = |arg: &std::ffi::OsStr| arg.to_str().unwrap().to_string();
    cmd.as_std().get_args().map(text).collect()
}

/// A variable the command sets, `None` when it removes it; panics when it leaves it alone.
fn env(cmd: &Command, name: &str) -> Option<String> {
    cmd.as_std()
        .get_envs()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .unwrap_or_else(|| panic!("{name} is left alone"))
        .1
        .map(|value| value.to_str().unwrap().to_string())
}

#[tokio::test]
async fn the_download_command_is_fixed() {
    let url = "https://github.com/owner/repo.git";
    let commands = |rev: Option<&Rev>, ssh_is_set: bool| {
        Download {
            git: Path::new("git"),
            url,
            rev,
            dir: Path::new("to"),
            work: Path::new("work"),
            hooks: Path::new("empty"),
            ssh_is_set,
        }
        .commands()
    };
    let settings = [
        "-c",
        "core.hooksPath=empty",
        "-c",
        "core.autocrlf=false",
        "-c",
        "core.longpaths=true",
        "-c",
        "protocol.allow=never",
        "-c",
        "protocol.https.allow=always",
        "-c",
        "protocol.ssh.allow=always",
        // Only in tests.
        "-c",
        "protocol.file.allow=always",
    ];
    let with = |rest: &[&str]| -> Vec<String> {
        settings.iter().chain(rest).map(|a| a.to_string()).collect()
    };
    let clone = ["clone", "--depth", "1", "--no-tags", "--single-branch"];

    let newest = commands(None, false);
    assert_eq!(newest.len(), 1);
    assert_eq!(
        args(&newest[0]),
        with(&[&clone[..], &["--", url, "to"]].concat())
    );
    assert_eq!(
        newest[0].as_std().get_current_dir(),
        Some(Path::new("work"))
    );

    let branch = commands(Some(&Rev::Ref("v1".into())), false);
    assert_eq!(branch.len(), 1);
    assert_eq!(
        args(&branch[0]),
        with(&[&clone[..], &["--branch=v1", "--", url, "to"]].concat())
    );

    let sha = "0123456789abcdef0123456789abcdef01234567";
    let commit = commands(Some(&Rev::Sha(sha.into())), false);
    let ran: Vec<_> = commit.iter().map(args).collect();
    assert_eq!(
        ran,
        [
            with(&["init", "to"]),
            with(&["fetch", "--depth", "1", "--", url, sha]),
            with(&["checkout", "--detach", "FETCH_HEAD"]),
        ]
    );
    let folders: Vec<_> = commit
        .iter()
        .map(|cmd| cmd.as_std().get_current_dir().unwrap())
        .collect();
    assert_eq!(
        folders,
        [Path::new("work"), Path::new("to"), Path::new("to")]
    );

    for cmd in newest.iter().chain(&branch).chain(&commit) {
        for (name, value) in [
            ("GIT_TERMINAL_PROMPT", Some("0")),
            ("GCM_INTERACTIVE", Some("never")),
            ("GIT_ASKPASS", Some("")),
            ("SSH_ASKPASS", Some("")),
            ("SSH_ASKPASS_REQUIRE", Some("never")),
            ("GIT_LFS_SKIP_SMUDGE", Some("1")),
            ("LC_ALL", Some("C")),
            ("GIT_SSH_COMMAND", Some("ssh -o BatchMode=yes")),
            ("LANGUAGE", None),
            ("GIT_DIR", None),
            ("GIT_WORK_TREE", None),
            ("GIT_COMMON_DIR", None),
            ("GIT_INDEX_FILE", None),
        ] {
            assert_eq!(env(cmd, name).as_deref(), value, "{name}");
        }
    }
    for cmd in commands(Some(&Rev::Sha(sha.into())), true) {
        let mut envs = cmd.as_std().get_envs();
        assert!(!envs.any(|(key, _)| key.eq_ignore_ascii_case("GIT_SSH_COMMAND")));
        let mut envs = cmd.as_std().get_envs();
        assert!(!envs.any(|(key, _)| key.eq_ignore_ascii_case("GIT_SSH")));
    }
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

#[tokio::test]
async fn downloads_a_repo() {
    let tmp = tempfile::tempdir().unwrap();
    let at = |name: &str| tmp.path().join(name);
    let work = at("work");
    fs::create_dir(&work).unwrap();

    let inner = at("inner");
    init(&inner);
    fs::write(inner.join("inner.txt"), "inner").unwrap();
    commit_all(&inner, "inner");

    let repo = at("repo");
    init(&repo);
    fs::write(repo.join("a.txt"), "one\n").unwrap();
    let first = commit_all(&repo, "one");
    sh(&["-C", s(&repo), "branch", "old"]);
    sh(&[
        "-C",
        s(&repo),
        "-c",
        "protocol.file.allow=always",
        "submodule",
        "--quiet",
        "add",
        &url_of(&inner),
        "sub",
    ]);
    fs::write(repo.join("a.txt"), "two\n").unwrap();
    let second = commit_all(&repo, "two");
    fs::write(repo.join("a.txt"), "three\n").unwrap();
    let third = commit_all(&repo, "three");

    let ran = at("hook-ran");
    let hook = at("hook");
    let script = format!("#!/bin/sh\necho > '{}'\n", s(&ran).replace('\\', "/"));
    fs::write(&hook, script).unwrap();
    hub_platform::make_executable(&hook).unwrap();

    let url = url_of(&repo);
    let revs = [
        (None, &third, "three\n"),
        (Some(Rev::Ref("old".into())), &first, "one\n"),
        (Some(Rev::Sha(second.clone())), &second, "two\n"),
    ];
    for (i, (rev, commit, text)) in revs.iter().enumerate() {
        let dir = at(&format!("to-{i}"));
        let got = download(&git(), &url, rev.as_ref(), &dir, &work).await;
        assert_eq!(got.as_ref(), Ok(*commit), "{rev:?}");
        assert_eq!(fs::read_to_string(dir.join("a.txt")).unwrap(), *text);
        assert!(!dir.join("sub").join("inner.txt").exists());
        assert_eq!(fs::read_dir(&work).unwrap().count(), 0);
    }

    // Downloaded files are never hooks; a template of the user's can put some there. Without the
    // setting the same command does run this one.
    let dir = at("to-0");
    fs::create_dir_all(dir.join(".git").join("hooks")).unwrap();
    fs::copy(&hook, dir.join(".git").join("hooks").join("post-checkout")).unwrap();
    let hooks = NoHooks::new(&work).unwrap();
    let again = Download {
        git: &git(),
        url: &url,
        rev: None,
        dir: &dir,
        work: &work,
        hooks: &hooks.0,
        ssh_is_set: true,
    };
    let checkout = ["checkout", "--detach", "HEAD"];
    run(again.command(&dir, &checkout), LIMIT).await.unwrap();
    assert!(!ran.exists());
    sh(&["-C", s(&dir), "checkout", "-q", "--detach", "HEAD"]);
    assert!(ran.exists());
}

#[tokio::test]
async fn the_newest_commit_is_what_a_download_gets() {
    let tmp = tempfile::tempdir().unwrap();
    let work = tmp.path().join("work");
    fs::create_dir(&work).unwrap();
    let repo = tmp.path().join("repo");
    init(&repo);
    let make = |name: &str| {
        fs::write(repo.join("a.txt"), name).unwrap();
        commit_all(&repo, name)
    };
    let with_message = |name: &str| {
        let who = [
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.invalid",
        ];
        let tag = ["-c", "tag.gpgsign=false", "tag", "-a", "-m", "x", name];
        sh(&[&["-C", s(&repo)], &who[..], &tag[..]].concat());
    };
    let first = make("one");
    sh(&["-C", s(&repo), "tag", "light"]);
    with_message("told");
    with_message("both");
    let second = make("two");
    sh(&["-C", s(&repo), "branch", "both"]);
    let third = make("three");
    // Listed too when git is asked for HEAD.
    let other = "refs/remotes/origin/HEAD";
    sh(&["-C", s(&repo), "update-ref", other, &first]);

    let url = url_of(&repo);
    let named = |name: &str| Some(Rev::Ref(name.to_string()));
    let revs = [
        (None, &third),
        (named("main"), &third),
        (named("light"), &first),
        (named("told"), &first),
        (named("both"), &second),
        (Some(Rev::Sha(second.clone())), &second),
    ];
    for (i, (rev, commit)) in revs.iter().enumerate() {
        let asked = newest(&git(), &url, rev.as_ref(), &work).await;
        assert_eq!(asked.unwrap().as_ref(), Some(*commit), "{rev:?}");
        assert_eq!(fs::read_dir(&work).unwrap().count(), 0);
        let to = tmp.path().join(format!("to-{i}"));
        let got = download(&git(), &url, rev.as_ref(), &to, &work).await;
        assert_eq!(got.as_ref(), Ok(*commit), "{rev:?}");
    }

    let gone = url_of(&tmp.path().join("no-such-repo"));
    assert!(newest(&git(), &gone, None, &work).await.is_err());
    assert_eq!(fs::read_dir(&work).unwrap().count(), 0);
}

#[tokio::test]
async fn asks_for_whole_names_only() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    init(&repo);
    let (git, url) = (git(), url_of(&repo));
    assert_eq!(newest(&git, &url, None, tmp.path()).await, Ok(None));

    fs::write(repo.join("a.txt"), "x").unwrap();
    commit_all(&repo, "x");
    sh(&["-C", s(&repo), "branch", "foo/v1"]);
    for name in ["v1", "none"] {
        let rev = Rev::Ref(name.into());
        let asked = newest(&git, &url, Some(&rev), tmp.path()).await;
        assert_eq!(asked, Ok(None), "{name}");
        let to = tmp.path().join(name);
        let got = download(&git, &url, Some(&rev), &to, tmp.path()).await;
        assert!(got.is_err(), "{name}");
    }

    let names = ["HEAD".to_string()];
    let id = "0123456789abcdef".repeat(4);
    for (commit, is_one) in [
        (&id[..40], true),
        (&id[..], true),
        (&id[..39], false),
        (&id.to_uppercase()[..40], false),
        ("ref: refs/heads/main", false),
    ] {
        let expected = is_one.then(|| commit.to_string());
        let listed = format!("{commit}\tHEAD\n");
        assert_eq!(commit_of(&listed, &names), expected, "{commit}");
        let listed = format!("{commit}\trefs/remotes/origin/HEAD\n");
        assert_eq!(commit_of(&listed, &names), None);
    }
}

#[test]
fn the_question_is_as_limited_as_a_download() {
    let url = "https://github.com/owner/repo.git";
    let (git, hooks, work) = (Path::new("git"), Path::new("empty"), Path::new("work"));
    let names = ["refs/heads/v1", "refs/tags/v1^{}"].map(str::to_string);
    for ssh_is_set in [false, true] {
        let clone = Download {
            git,
            url,
            rev: None,
            dir: Path::new("to"),
            work,
            hooks,
            ssh_is_set,
        };
        let clone = clone.commands().remove(0);
        let asks = question(git, hooks, ssh_is_set, work, url, &names);

        let of_clone = args(&clone);
        let limits = of_clone.iter().position(|arg| arg == "clone").unwrap();
        let rest = ["ls-remote", "--", url, &names[0], &names[1]];
        let rest = rest.map(str::to_string);
        assert_eq!(args(&asks), [&of_clone[..limits], &rest].concat());
        let (asks, clone) = (asks.as_std(), clone.as_std());
        assert!(asks.get_envs().eq(clone.get_envs()));
        assert_eq!(asks.get_current_dir(), clone.get_current_dir());
    }
}

#[tokio::test]
async fn a_download_that_fails() {
    let tmp = tempfile::tempdir().unwrap();
    let url = url_of(&tmp.path().join("no-such-repo"));
    let to = tmp.path().join("to");
    let error = download(&git(), &url, None, &to, tmp.path())
        .await
        .unwrap_err();
    assert!(!error.is_empty());
    assert!(!error.starts_with("git failed"), "{error}");

    let refused = "fatal: unable to access 'https://user:hunter2secret@host.example/r.git/'";
    let fake = write_recording_cli(
        tmp.path(),
        "secret",
        &CliScript {
            stderr: vec![refused.into()],
            exit_code: 128,
            ..CliScript::default()
        },
    )
    .unwrap();
    let error = download(&fake, &url, None, &to, tmp.path())
        .await
        .unwrap_err();
    assert!(error.starts_with("fatal: unable to access"), "{error}");
    assert!(!error.contains("hunter2secret"), "{error}");

    let missing = tmp.path().join("no-git");
    let error = download(&missing, &url, None, &to, tmp.path())
        .await
        .unwrap_err();
    assert!(error.starts_with("Couldn't run git: "), "{error}");
}

#[tokio::test]
async fn a_repo_without_commits() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    init(&repo);
    let to = tmp.path().join("to");
    let done = download(&git(), &url_of(&repo), None, &to, tmp.path()).await;
    assert_eq!(done, Err("This repository has no commits.".to_string()));
}

#[tokio::test]
async fn a_repo_with_a_name_that_cannot_be_written() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    init(&repo);
    let file = tmp.path().join("x");
    fs::write(&file, "x").unwrap();
    let blob = sh(&["-C", s(&repo), "hash-object", "-w", s(&file)]);
    // Refused on every OS, as `a:b.txt` is on Windows.
    let list = tmp.path().join("list");
    fs::write(&list, format!("100644 blob {blob}\t.git\n")).unwrap();
    let made = std::process::Command::new(git())
        .args(["-C", s(&repo), "mktree"])
        .stdin(fs::File::open(&list).unwrap())
        .output()
        .unwrap();
    let tree = String::from_utf8(made.stdout).unwrap();
    let commit = sh(&[
        "-C",
        s(&repo),
        "-c",
        "user.name=test",
        "-c",
        "user.email=test@example.invalid",
        "commit-tree",
        tree.trim(),
        "-m",
        "x",
    ]);
    sh(&["-C", s(&repo), "update-ref", "refs/heads/main", &commit]);
    let to = tmp.path().join("to");
    let done = download(&git(), &url_of(&repo), None, &to, tmp.path()).await;
    assert_eq!(done, Err("error: invalid path '.git'".to_string()));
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

/// A git that never ends, and starts another process.
fn stuck_git(dir: &Path) -> PathBuf {
    let script = CliScript {
        grandchild: true,
        stay_after_eof: true,
        ..CliScript::default()
    };
    write_recording_cli(dir, "git", &script).unwrap()
}

/// What the fake git at `git` was run with, once its other process runs too.
async fn started(git: &Path) -> Recording {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        if let Ok(run) = read_recording(git)
            && run.grandchild_pid.is_some()
        {
            return run;
        }
        assert!(Instant::now() < deadline, "the fake git did not start");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn assert_gone(run: &Recording) {
    let platform = hub_platform::native();
    let deadline = Instant::now() + Duration::from_secs(5);
    for pid in [run.pid, run.grandchild_pid.unwrap()] {
        while platform.is_alive(pid) {
            assert!(Instant::now() < deadline, "{pid} still runs");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

#[tokio::test]
async fn dropping_a_download_ends_git() {
    let tmp = tempfile::tempdir().unwrap();
    let git = stuck_git(tmp.path());
    let work = tmp.path().join("work");
    fs::create_dir(&work).unwrap();
    let dir = tmp.path().join("to");
    let run_of_it = tokio::select! {
        run = started(&git) => run,
        done = download(&git, "https://host.example/r.git", None, &dir, &work) => {
            panic!("it ended: {done:?}")
        }
    };
    assert_gone(&run_of_it).await;
    assert_eq!(fs::read_dir(&work).unwrap().count(), 0);

    // Its own limit.
    fs::remove_file(format!("{}.rec", git.display())).unwrap();
    let cmd = plain(&git, tmp.path());
    let (run_of_it, done) = tokio::join!(started(&git), run(cmd, Duration::from_secs(10)));
    assert_eq!(done.unwrap_err(), "git took too long");
    assert_gone(&run_of_it).await;
}
