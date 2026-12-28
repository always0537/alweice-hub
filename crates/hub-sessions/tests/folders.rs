//! Each session's `folder`: what git says about its working folder, kept up to date while git
//! changes outside the Hub, and kept across a restart. Real git runs in folders the tests make;
//! every agent runs on the script driver (`Hooks::session_script`).

#![cfg(feature = "testing")]

mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::TestCore;
use common::live::*;
use serde_json::{Value, json};

/// The machine's git (CI has one).
fn git() -> PathBuf {
    hub_platform::find_executable("git", std::env::var_os("PATH").as_deref())
        .unwrap_or_else(|| panic!("git is not on PATH"))
}

/// Runs git with `args`; fails the test when git fails.
fn sh(args: &[&str]) {
    let out = std::process::Command::new(git())
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn s(path: &Path) -> &str {
    path.to_str().unwrap()
}

/// A repo with one commit at `dir`.
fn repo(dir: &Path) {
    sh(&["init", "-q", "-b", "main", s(dir)]);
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

fn worktree(main: &Path, path: &Path, branch: &str) {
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

/// A core looking at the folders every 100 ms, whose sessions each get an agent session id of
/// their own; with an agent.
fn polling() -> (TestCore, String) {
    let c = core_with(|c| c.hooks_mut().folders_poll = Some(Duration::from_millis(100)));
    write_script(&c, live(json!({"agentSessionId": null}), json!({})));
    let agent = add_agent(&c, None, "Work");
    (c, agent)
}

/// A folder for the test's repos.
fn place(c: &TestCore) -> PathBuf {
    let dir = c.dir.path().join("repos");
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Starts a session in `cwd`; returns its id.
fn start_in(c: &TestCore, agent: &str, cwd: &Path) -> String {
    let r = send(
        c,
        "POST",
        "/api/sessions",
        Some(&create_body(agent, s(cwd), "hi")),
    );
    assert_eq!(r.status, 201, "{}", r.body);
    r.json()["id"].as_str().unwrap().to_string()
}

fn folder(c: &TestCore, id: &str) -> Value {
    list(c)
        .into_iter()
        .find(|v| v["id"] == id)
        .unwrap_or_else(|| panic!("{id} is not in the list"))["folder"]
        .clone()
}

/// Asks `check` every 50 ms until it holds; fails the test after 5 seconds, with the last list.
fn wait_for(c: &TestCore, what: &str, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !check() {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {what}: {:#}",
            Value::Array(list(c))
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn keys(v: &Value) -> Vec<&str> {
    let mut keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort_unstable();
    keys
}

#[test]
fn folder_has_its_shape() {
    let (c, agent) = polling();
    let plain = start_in(&c, &agent, &work(&c));
    let r = place(&c).join("r");
    repo(&r);
    let in_repo = start_in(&c, &agent, &r);
    wait_for(&c, "the repo", || folder(&c, &in_repo)["kind"] == "main");

    for session in list(&c) {
        let f = &session["folder"];
        assert_eq!(
            keys(f),
            [
                "branch", "gitError", "head", "key", "kind", "missing", "repo", "subpath"
            ],
            "{f}"
        );
        let cwd = session["cwd"].as_str().unwrap();
        assert_eq!(f["key"], hub_platform::dir_key(Path::new(cwd)));
    }
    let f = folder(&c, &in_repo);
    assert_eq!(keys(&f["repo"]), ["key", "name", "root"]);
    assert_eq!(f["repo"]["name"], "r");
    assert_eq!(f["branch"], "main");
    assert_eq!(f["missing"], false);
    assert_eq!(f["gitError"], Value::Null);
    wait_for(&c, "the plain folder", || {
        folder(&c, &plain)["kind"] == "plain"
    });
    assert_eq!(folder(&c, &plain)["repo"], Value::Null);
}

#[test]
fn sessions_get_their_folders() {
    let (c, agent) = polling();
    let base = place(&c);
    let r = base.join("r");
    repo(&r);
    std::fs::create_dir(r.join("web")).unwrap();
    worktree(&r, &base.join("wt1"), "feat-1");
    worktree(&r, &base.join("wt2"), "feat-2");
    let p = base.join("p");
    std::fs::create_dir(&p).unwrap();
    let ids: Vec<String> = [
        r.clone(),
        r.join("web"),
        base.join("wt1"),
        base.join("wt2"),
        p,
    ]
    .iter()
    .map(|cwd| start_in(&c, &agent, cwd))
    .collect();
    wait_for(&c, "every folder", || {
        ids.iter().all(|id| folder(&c, id)["kind"] != "unknown")
    });
    let f: Vec<Value> = ids.iter().map(|id| folder(&c, id)).collect();
    assert_eq!(f[0]["kind"], "main");
    assert_eq!(f[0]["subpath"], Value::Null);
    assert_eq!(f[1]["kind"], "main");
    assert_eq!(f[1]["subpath"], "web");
    assert_eq!(f[2]["kind"], "worktree");
    assert_eq!(f[2]["branch"], "feat-1");
    assert_eq!(f[3]["kind"], "worktree");
    assert_eq!(f[3]["branch"], "feat-2");
    assert_eq!(f[4]["kind"], "plain");
    for key in ["repo", "branch", "head"] {
        assert_eq!(f[4][key], Value::Null, "{key}");
    }
    for other in &f[1..4] {
        assert_eq!(other["repo"]["key"], f[0]["repo"]["key"]);
    }
}

#[test]
fn branch_changes_within_5_seconds() {
    let (c, agent) = polling();
    let base = place(&c);
    let (r, wt) = (base.join("r"), base.join("wt"));
    repo(&r);
    worktree(&r, &wt, "feat");
    let id = start_in(&c, &agent, &wt);
    wait_for(&c, "the worktree", || folder(&c, &id)["branch"] == "feat");

    sh(&["-C", s(&wt), "checkout", "-q", "--detach"]);
    wait_for(&c, "detached", || {
        let f = folder(&c, &id);
        f["branch"].is_null() && f["head"].as_str().is_some_and(|h| h.len() == 7)
    });
    sh(&["-C", s(&wt), "checkout", "-q", "-b", "other"]);
    wait_for(&c, "the new branch", || {
        folder(&c, &id)["branch"] == "other"
    });
}

#[test]
fn worktree_gone_and_back() {
    let (c, agent) = polling();
    let base = place(&c);
    let (r, wt) = (base.join("r"), base.join("wt"));
    repo(&r);
    worktree(&r, &wt, "feat");
    let id = start_in(&c, &agent, &wt);
    wait_for(&c, "the worktree", || folder(&c, &id)["kind"] == "worktree");

    std::fs::remove_dir_all(&wt).unwrap();
    wait_for(&c, "missing", || folder(&c, &id)["missing"] == true);
    assert_eq!(folder(&c, &id)["kind"], "worktree");

    sh(&["-C", s(&r), "worktree", "prune"]);
    worktree(&r, &wt, "again");
    wait_for(&c, "back", || {
        let f = folder(&c, &id);
        f["missing"] == false && f["branch"] == "again"
    });
    let r = send(&c, "DELETE", &format!("/api/sessions/{id}"), None);
    assert_eq!(r.status, 204, "{}", r.body);
}

#[test]
fn new_worktree_joins_its_repo() {
    let (c, agent) = polling();
    let base = place(&c);
    let r = base.join("r");
    repo(&r);
    let main = start_in(&c, &agent, &r);
    wait_for(&c, "the repo", || folder(&c, &main)["kind"] == "main");

    worktree(&r, &base.join("new"), "new");
    let linked = start_in(&c, &agent, &base.join("new"));
    wait_for(&c, "the new worktree", || {
        folder(&c, &linked)["kind"] == "worktree"
    });
    assert_eq!(
        folder(&c, &linked)["repo"]["key"],
        folder(&c, &main)["repo"]["key"]
    );
}

#[test]
fn restart_keeps_the_last_known() {
    let (mut c, agent) = polling();
    let base = place(&c);
    let (r, wt) = (base.join("r"), base.join("wt"));
    repo(&r);
    worktree(&r, &wt, "feat");
    let main = start_in(&c, &agent, &r);
    let linked = start_in(&c, &agent, &wt);
    wait_for(&c, "both folders", || {
        folder(&c, &main)["kind"] == "main" && folder(&c, &linked)["kind"] == "worktree"
    });

    // No git: the last known stays, with the reason.
    c.hooks_mut().git = Some(PathBuf::new());
    c.restart();
    wait_for(&c, "git not found", || {
        [&main, &linked]
            .iter()
            .all(|id| folder(&c, id)["gitError"] == "git not found")
    });
    let f = folder(&c, &linked);
    assert_eq!(f["kind"], "worktree");
    assert_eq!(f["branch"], "feat");
    assert_eq!(f["repo"]["name"], "r");
    assert_eq!(folder(&c, &main)["kind"], "main");

    // Gone before a restart: known as it was, and missing, from the first list.
    std::fs::remove_dir_all(&wt).unwrap();
    wait_for(&c, "missing", || folder(&c, &linked)["missing"] == true);
    c.restart();
    let f = folder(&c, &linked);
    assert_eq!(f["kind"], "worktree");
    assert_eq!(f["missing"], true);
}

/// A `folders` row no session uses (its session went while the core was not looking) goes at
/// the next start; a new session in that folder then gets its folder within 5 seconds.
#[test]
fn left_rows_go_at_the_start() {
    let (mut c, agent) = polling();
    let r = place(&c).join("r");
    repo(&r);
    let first = start_in(&c, &agent, &r);
    wait_for(&c, "the repo", || folder(&c, &first)["kind"] == "main");
    let key = folder(&c, &first)["key"].as_str().unwrap().to_string();
    let rows = |c: &TestCore| -> i64 {
        c.db()
            .query_row(
                "SELECT COUNT(*) FROM folders WHERE cwd_key = ?1",
                [&key],
                |r| r.get(0),
            )
            .unwrap()
    };
    wait_for(&c, "the row", || rows(&c) == 1);

    // The session leaves the list behind the core's back: its folder's row is left.
    c.db()
        .execute("DELETE FROM sessions WHERE id = ?1", [&first])
        .unwrap();
    c.restart();
    assert_eq!(rows(&c), 0);

    let second = start_in(&c, &agent, &r);
    wait_for(&c, "the new session's folder", || {
        folder(&c, &second)["kind"] == "main"
    });
}
