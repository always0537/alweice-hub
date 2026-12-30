#![cfg(feature = "testing")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use common::*;
use serde_json::{Value, json};

struct Remote {
    log: PathBuf,
    gate: PathBuf,
    pid: PathBuf,
}

fn slashed(path: &Path) -> String {
    s(path).replace('\\', "/")
}

impl Remote {
    fn of(w: &World) -> Remote {
        let at = |name| w.at(name);
        Remote {
            log: at("log"),
            gate: at("gate"),
            pid: at("pid"),
        }
    }

    fn answers_with(&self, repo: &Path, then: &str) {
        let program = format!("echo x >> '{}'; {then}", slashed(&self.log));
        run(repo, &["config", "remote.origin.uploadpack", &program]);
    }

    fn answers(&self, repo: &Path) {
        self.answers_with(repo, "git-upload-pack");
    }

    fn answers_after_the_gate(&self, repo: &Path) {
        let gate = slashed(&self.gate);
        let wait = format!("while [ ! -e '{gate}' ]; do sleep 0.05; done; git-upload-pack");
        self.answers_with(repo, &wait);
    }

    fn never_answers(&self, repo: &Path) {
        let pid = slashed(&self.pid);
        let stay = format!(
            "(cat /proc/$$/winpid 2>/dev/null || echo $$) > '{pid}'; \
             while :; do sleep 1; done #"
        );
        self.answers_with(repo, &stay);
    }

    fn asked(&self) -> usize {
        let log = fs::read_to_string(&self.log).unwrap_or_default();
        log.lines().count()
    }
}

fn commit_elsewhere(w: &World, bare: &Path, branch: &str, commits: usize) {
    let clone = w.at("elsewhere");
    if !clone.exists() {
        sh(&["clone", "-q", s(bare), s(&clone)]);
        set_up(&clone);
    }
    run(&clone, &["checkout", "-q", "-B", branch, "origin/main"]);
    for i in 0..commits {
        commit_file(&clone, &format!("{branch}-{i}.txt"), "1\n");
    }
    let tag = format!("news-of-{branch}");
    run(&clone, &["tag", &tag]);
    run(&clone, &["push", "-q", "origin", branch, &tag]);
}

fn bare_of(repo: &Path) -> PathBuf {
    PathBuf::from(format!("{}-origin.git", s(repo)))
}

#[test]
fn news_of_the_remote() {
    let w = world();
    let repo = w.pushed_repo("r");
    commit_elsewhere(&w, &bare_of(&repo), "main", 3);
    assert_eq!(w.changes(&repo)["behind"], 0);
    assert_eq!(w.fetch(&repo), json!({ "problem": null }));
    let seen = w.changes(&repo);
    assert_eq!((&seen["behind"], &seen["ahead"]), (&json!(3), &json!(0)));
    assert_eq!(seen["fetchProblem"], Value::Null);
}

#[test]
fn only_the_remote_refs_change() {
    let w = world();
    let repo = w.pushed_repo("r");
    run(&repo, &["branch", "side"]);
    run(&repo, &["push", "-q", "origin", "side"]);
    let mirror = "+refs/heads/*:refs/heads/*";
    run(&repo, &["config", "remote.origin.fetch", mirror]);
    run(&repo, &["config", "remote.origin.tagOpt", "--tags"]);
    commit_elsewhere(&w, &bare_of(&repo), "main", 1);
    commit_elsewhere(&w, &bare_of(&repo), "side", 1);

    let kept = || {
        let mut state = state_of(&repo);
        let remotes = [".git/refs/remotes", ".git/logs/refs/remotes"];
        state.retain(|path, _| !remotes.iter().any(|r| path.starts_with(repo.join(r))));
        state
    };
    let record = || run(&repo, &["rev-parse", "refs/remotes/origin/side"]);
    let (before, side) = (kept(), record());
    assert_eq!(w.fetch(&repo)["problem"], Value::Null);
    assert_ne!(record(), side);
    assert_eq!(kept(), before);
    assert!(!repo.join(".git/FETCH_HEAD").exists());
}

#[test]
fn a_remote_that_cannot_be_read() {
    let w = world();
    let alone = w.repo("alone");
    assert_eq!(w.fetch(&alone), json!({ "problem": null }));

    for (name, url) in [
        ("nowhere", s(&w.at("no-such-repo")).to_string()),
        (
            "with-password",
            "http://me:hunter2secret@127.0.0.1:1/r.git".to_string(),
        ),
    ] {
        let repo = w.repo(name);
        run(&repo, &["remote", "add", "origin", &url]);
        let r = w.post_fetch(&repo);
        assert_eq!(r.status, 200, "{}", r.body);
        assert!(!r.body.contains("hunter2secret"), "{}", r.body);
        let problem = r.json()["problem"].take();
        assert!(problem.as_str().is_some_and(|p| !p.is_empty()), "{name}");
        assert_eq!(w.changes(&repo)["fetchProblem"], problem, "{name}");
    }

    let repo = w.repo("no-key");
    let url = "ssh://me@host.example/r.git";
    run(&repo, &["remote", "add", "origin", url]);
    let ssh = "echo '** WARNING: something else' >&2; \
               echo 'Permission denied (publickey).' >&2; exit 255 #";
    run(&repo, &["config", "core.sshCommand", ssh]);
    run(&repo, &["config", "ssh.variant", "ssh"]);
    let problem = w.fetch(&repo)["problem"].take();
    assert_eq!(problem, "Permission denied (publickey).");
}

#[test]
fn not_again_so_soon() {
    let w = world();
    let repo = w.pushed_repo("r");
    let tree = w.at("tree");
    worktree(&repo, &tree, "fix");
    w.follow(&tree);
    let remote = Remote::of(&w);
    remote.answers(&repo);

    w.fetch(&repo);
    assert_eq!(remote.asked(), 1);
    w.core.clock.advance(29);
    w.fetch(&repo);
    w.fetch(&tree);
    assert_eq!(remote.asked(), 1);
    w.core.clock.advance(1);
    w.fetch(&repo);
    assert_eq!(remote.asked(), 2);

    w.core.clock.advance(30);
    remote.answers_after_the_gate(&repo);
    std::thread::scope(|scope| {
        let both = [&repo, &tree].map(|folder| scope.spawn(|| w.fetch(folder)));
        wait_until("the fetch to start", || remote.asked() == 3);
        assert_eq!(w.get("/api/git/changes").status, 400);
        fs::write(&remote.gate, "").unwrap();
        for one in both {
            assert_eq!(one.join().unwrap()["problem"], Value::Null);
        }
    });
    assert_eq!(remote.asked(), 3);
}

#[test]
fn a_slow_remote_is_left_alone() {
    let hooks = Hooks {
        fetch_limit: Some(Duration::from_secs(10)),
        ..Hooks::default()
    };
    let mut w = world_with(hooks, Some(git()));
    let repo = w.pushed_repo("r");
    let remote = Remote::of(&w);
    remote.never_answers(&repo);
    let problem = w.fetch(&repo)["problem"].take();
    assert_eq!(problem, "The remote did not answer within 10 seconds");
    let pid = fs::read_to_string(&remote.pid).unwrap();
    let pid = pid.trim().parse().unwrap();
    let platform = hub_platform::native();
    wait_until("the remote's program to end", || !platform.is_alive(pid));

    remote.answers(&repo);
    w.core.clock.advance(30);
    assert_eq!(w.fetch(&repo)["problem"], problem);
    assert_eq!(w.changes(&repo)["fetchProblem"], problem);
    assert_eq!(remote.asked(), 1);
    w.core.clock.advance(30 * 60 - 30);
    w.cookie = sign_in(&w.core);
    assert_eq!(w.fetch(&repo)["problem"], Value::Null);
    assert_eq!(remote.asked(), 2);
}

#[test]
fn a_branch_deleted_at_the_remote() {
    let w = world();
    for (name, push) in [
        ("tracked", &["push", "-q", "-u", "origin", "fix"][..]),
        ("untracked", &["push", "-q", "origin", "fix"]),
    ] {
        let repo = w.pushed_repo(name);
        run(&repo, &["config", "fetch.prune", "true"]);
        run(&repo, &["checkout", "-q", "-b", "fix"]);
        commit_file(&repo, "a.txt", "1\n");
        run(&repo, push);
        run(&bare_of(&repo), &["branch", "-q", "-D", "fix"]);
        assert_eq!(w.fetch(&repo)["problem"], Value::Null);
        run(&repo, &["rev-parse", "refs/remotes/origin/fix"]);
        assert_eq!(w.changes(&repo)["ahead"], 0, "{name}");
    }
}

#[test]
fn each_remote_on_its_own() {
    let hooks = Hooks {
        fetch_limit: Some(Duration::from_secs(10)),
        ..Hooks::default()
    };
    let w = world_with(hooks, Some(git()));
    let repo = w.pushed_repo("r");
    let company = w.add_remote(&repo, "company");
    let tree = w.at("tree");
    worktree(&repo, &tree, "fix");
    run(&tree, &["push", "-q", "-u", "company", "fix"]);
    w.follow(&tree);
    let clone = w.at("clone");
    sh(&["clone", "-q", "-b", "fix", s(&company), s(&clone)]);
    set_up(&clone);
    let news = |name: &str| {
        commit_file(&clone, name, "1\n");
        run(&clone, &["push", "-q", "origin", "fix"]);
    };
    let problem_and_behind = |folder: &Path| {
        let seen = w.changes(folder);
        (seen["fetchProblem"].clone(), seen["behind"].clone())
    };

    news("1.txt");
    assert_eq!(w.fetch(&repo)["problem"], Value::Null);
    assert_eq!(w.fetch(&tree)["problem"], Value::Null);
    assert_eq!(problem_and_behind(&tree), (Value::Null, json!(1)));

    news("2.txt");
    w.core.clock.advance(30);
    let url = run(&repo, &["remote", "get-url", "origin"]);
    let nowhere = w.at("no-such-repo");
    run(&repo, &["remote", "set-url", "origin", s(&nowhere)]);
    let failed = w.fetch(&repo)["problem"].take();
    assert!(failed.is_string());
    assert_eq!(problem_and_behind(&tree), (Value::Null, json!(1)));
    assert_eq!(w.fetch(&tree)["problem"], Value::Null);
    assert_eq!(problem_and_behind(&tree), (Value::Null, json!(2)));
    assert_eq!(problem_and_behind(&repo).0, failed);

    news("3.txt");
    w.core.clock.advance(30);
    run(&repo, &["remote", "set-url", "origin", &url]);
    Remote::of(&w).never_answers(&repo);
    let slow = w.fetch(&repo)["problem"].take();
    assert_eq!(slow, "The remote did not answer within 10 seconds");
    assert_eq!(w.fetch(&tree)["problem"], Value::Null);
    assert_eq!(problem_and_behind(&tree), (Value::Null, json!(3)));
    assert_eq!(problem_and_behind(&repo).0, slow);
}

#[test]
fn the_reason_and_not_the_address_is_told() {
    let w = world();
    let repo = w.pushed_repo("r");
    let bare = bare_of(&repo);
    run(&repo, &["push", "-q", "origin", "main:fix"]);
    run(&bare, &["branch", "-q", "-D", "fix"]);
    run(&bare, &["branch", "fix/one", "main"]);
    let problem = w.fetch(&repo)["problem"].take();
    assert!(problem.as_str().unwrap().starts_with("error:"), "{problem}");
}
