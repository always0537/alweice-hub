#![cfg(feature = "testing")]

mod common;

use std::path::{Path, PathBuf};

use common::*;
use serde_json::{Value, json};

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
