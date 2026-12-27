//! A project's plugins in the agents' own files there (PRD-64). The projects are real Git
//! repositories in the test's folder; the agents' plugins are in memory (`common::plugins`), but
//! what is written to a project is written as the real adapters do. No real CLI and no real account
//! is ever touched.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::TestCore;
use common::live::{calls, live, script_path, send, wait_until, write_script};
use common::machines::browser;
use common::plugins::{
    FakePlugins, NotedGit, Repo, core_with_agents_and, default_dir, events, sent, sh,
};
use hub_platform::dir_key;
use serde_json::{Value, json};

/// A core whose sessions run on the script driver, with an agent of each of `kinds` signed in.
fn core(
    kinds: &[&str],
    configure: impl FnOnce(&mut TestCore),
) -> (TestCore, String, FakePlugins, Vec<String>) {
    let (c, cookie, fake, ids) = core_with_agents_and(kinds, |c| {
        c.session_script = Some(script_path(c));
        configure(c);
    });
    for kind in kinds {
        sign_in_to(&default_dir(&c, kind));
    }
    (c, cookie, fake, ids)
}

/// Has every kind of agent look signed in with the folder `dir`.
fn sign_in_to(dir: &Path) {
    let token = "antigravity-cli/antigravity-oauth-token";
    for file in [".credentials.json", "auth.json", token] {
        fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
        fs::write(dir.join(file), "").unwrap();
    }
}

fn start(c: &TestCore, agent: &str, cwd: &Path) -> String {
    // An agent's sessions have different ids.
    let id = format!("aaaaaaaa-0000-4000-8000-{:012}", calls(c).len() + 1);
    write_script(c, live(json!({ "agentSessionId": id }), json!({})));
    let body = json!({ "agentId": agent, "cwd": cwd, "text": "" }).to_string();
    let r = send(c, "POST", "/api/sessions", Some(&body));
    assert_eq!(r.status, 201, "{}", r.body);
    r.json()["id"].as_str().unwrap().to_string()
}

fn end(c: &TestCore, id: &str) {
    let r = send(c, "POST", &format!("/api/sessions/{id}/end"), Some("{}"));
    assert!(r.status < 300, "{}", r.body);
    wait_until("the session to end", || {
        let sessions = common::live::list(c);
        let session = sessions.iter().find(|session| session["id"] == id);
        session.unwrap()["state"] == "ended"
    });
}

/// Takes a session that has ended off the list.
fn forget(c: &TestCore, id: &str) {
    let r = send(c, "DELETE", &format!("/api/sessions/{id}"), None);
    assert!(r.status < 300, "{}", r.body);
}

fn new_dir(c: &TestCore, name: &str) -> PathBuf {
    let dir = c.dir.path().join(name);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn new_repo(c: &TestCore, name: &str) -> PathBuf {
    Repo::new(c, name, &[("a.txt", "a")]).dir
}

/// The key of the project at `root`.
fn key(root: &Path) -> String {
    match root.join(".git").exists() {
        true => dir_key(&root.join(".git")),
        false => dir_key(root),
    }
}

fn projects(c: &TestCore, cookie: &str) -> Vec<Value> {
    let r = browser(c, cookie, "GET", "/api/plugins/hub", None);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["projects"].as_array().unwrap().clone()
}

/// Waits until the projects with sessions are those at `roots`, in this order.
fn wait_for_projects(c: &TestCore, cookie: &str, roots: &[&Path]) {
    let expected: Vec<Value> = roots.iter().map(|root| json!(root)).collect();
    wait_until("the projects", || {
        let shown = projects(c, cookie);
        let shown = shown.iter().map(|project| project["root"].clone());
        shown.collect::<Vec<Value>>() == expected
    });
}

#[test]
fn the_projects_are_those_with_conversations() {
    let mut git = None;
    let (c, cookie, _, ids) = core(&["claude", "codex"], |c| {
        let noted = NotedGit::new(c);
        // The folders of the sessions are looked at with it too.
        c.git = Some(noted.path.clone());
        git = Some(noted);
    });
    let git = git.unwrap();
    assert_eq!(projects(&c, &cookie), [Value::Null; 0]);

    let repo = new_repo(&c, "Beta");
    let linked = new_dir(&c, "trees").join("linked");
    let add = ["worktree", "add", "-q", linked.to_str().unwrap(), "-b", "x"];
    sh(&repo, &add);
    let plain = new_dir(&c, "alpha");
    let mut socket = events(&c);
    let in_worktree = start(&c, &ids[0], &linked);
    wait_for_projects(&c, &cookie, &[&repo]);
    let was_told = sent(&c, &mut socket)
        .iter()
        .any(|event| event["type"] == "plugins.changed" && event["data"] == json!({"done": true}));
    assert!(was_told);
    let in_repo = start(&c, &ids[1], &repo);
    let in_plain = start(&c, &ids[0], &plain);
    wait_for_projects(&c, &cookie, &[&plain, &repo]);

    let set = "INSERT INTO project_switches (kind, project_key, plugin, is_on)
               VALUES (?1, ?2, ?3, ?4)";
    c.db()
        .execute(set, ("codex", key(&repo), "jira", false))
        .unwrap();
    let runs = git.runs().len();
    let shown = projects(&c, &cookie);
    assert_eq!(git.runs().len(), runs);
    assert_eq!(
        shown[0],
        json!({ "key": key(&plain), "name": "alpha", "root": plain, "set": {}, "problems": {} })
    );
    assert_eq!(shown[1]["key"], key(&repo));
    assert_eq!(shown[1]["name"], "Beta");
    assert_eq!(shown[1]["set"], json!({ "codex": { "jira": false } }));

    // One that ended still counts; the last one that goes takes the project along.
    for id in [&in_repo, &in_worktree, &in_plain] {
        end(&c, id);
    }
    forget(&c, &in_worktree);
    forget(&c, &in_plain);
    wait_for_projects(&c, &cookie, &[&repo]);
    forget(&c, &in_repo);
    wait_for_projects(&c, &cookie, &[]);
}
