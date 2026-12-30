#![cfg(feature = "test-hooks")]

//! An outside service (PRD-72) that is off for an agent, or for one kind of agent in a project.

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::live::{add_agent, work, work_text};
use common::messages::Hub;
use common::plugins::{Repo, default_dir, repo_key, sh};
use common::quota::{cli, until};
use common::services::{Call, asked, hub_with_jira, questions, service_tools, set};
use hub_platform::testing::{write_failing_cli, write_fake_cli};
use hub_services::testing::{FakeService, Step};
use serde_json::{Value, json};

const OFF: &str = "The user turned Jira off for this session in Alweice Hub.";
const TOOLS: [&str; 2] = ["jira_read", "jira_write"];

fn hub() -> (Hub, FakeService) {
    hub_with_jira(|_| {})
}

fn put(hub: &Hub, body: Value) {
    let r = hub.page("PUT", "/api/services/jira/switches", &body.to_string());
    assert_eq!(r.status, 200, "{}", r.body);
}

fn set_agent(hub: &Hub, agent: &str, on: bool) {
    put(hub, json!({ "machine": "local", "agent": agent, "on": on }));
}

/// Sets it for the Claude Code agents.
fn set_project(hub: &Hub, project: &str, on: Value) {
    let body = json!({ "machine": "local", "project": project, "kind": "claude", "on": on });
    put(hub, body);
}

/// A signed-in Claude Code agent besides the one there is.
fn other_claude(hub: &Hub) -> String {
    let dir = hub.c.home().join(".claude-other");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join(".credentials.json"), "").unwrap();
    add_agent(&hub.c, dir.to_str(), "Other")
}

fn codex(hub: &Hub) -> String {
    write_fake_cli(&hub.c.bin(), "codex", "1.0.0").unwrap();
    let dir = default_dir(&hub.c, "codex");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("auth.json"), "").unwrap();
    hub_sessions::testing::live::add_agent(&hub.c, "codex", None, "Codex")
}

/// A repo, and the key of its project.
fn repo(hub: &Hub) -> (PathBuf, String) {
    let dir = Repo::new(&hub.c, "one", &[("a.txt", "a")]).dir;
    let key = repo_key(&dir);
    (dir, key)
}

fn start_in(hub: &Hub, agent: &str, dir: &Path) -> Value {
    hub.start_in(agent, dir.to_str().unwrap(), "")
}

fn read(hub: &Hub, session: &Value) -> Result<String, String> {
    hub.tool(session, "jira_read", json!({}))
}

fn off() -> Result<String, String> {
    Err(OFF.to_string())
}

fn done() -> Result<String, String> {
    Ok("done".to_string())
}

#[test]
fn a_start_without_the_service() {
    let (hub, _fake) = hub();
    let none: [&str; 0] = [];
    set_agent(&hub, &hub.agent, false);
    let session = hub.start("");
    assert_eq!(service_tools(&hub, &session), none);
    set_agent(&hub, &hub.agent, true);

    let (repo, key) = repo(&hub);
    let linked = hub.c.dir.path().join("linked");
    let linked_text = linked.to_str().unwrap();
    sh(&repo, &["worktree", "add", "-q", linked_text, "-b", "x"]);
    set_project(&hub, &key, json!(false));
    let given = |dir: &Path| service_tools(&hub, &start_in(&hub, &hub.agent, dir));
    assert_eq!(given(&repo), none);
    assert_eq!(given(&linked), none);
    assert_eq!(given(&work(&hub.c)), TOOLS);
}

#[test]
fn turned_off_while_it_runs() {
    let (hub, fake) = hub();
    let other = other_claude(&hub);
    let (mine, others) = (hub.start(""), hub.start_in(&other, &work_text(&hub.c), ""));
    set_agent(&hub, &hub.agent, false);
    assert_eq!(read(&hub, &mine), off());
    assert!(fake.calls().is_empty());
    assert_eq!(read(&hub, &others), done());
    assert_eq!(fake.calls().len(), 1);
    set_agent(&hub, &hub.agent, true);
    assert_eq!(read(&hub, &mine), done());

    let codex = codex(&hub);
    let (repo, key) = repo(&hub);
    let here = start_in(&hub, &hub.agent, &repo);
    let of_codex = start_in(&hub, &codex, &repo);
    // A call the service already has ends as it does; the next one is not made.
    let held = fake.hold(Step::Call);
    let under_way = Call::start(&hub, &here, "jira_write");
    held.reached();
    let calls = fake.calls().len();
    set_project(&hub, &key, json!(false));
    assert_eq!(read(&hub, &here), off());
    assert_eq!(fake.calls().len(), calls);
    held.release();
    assert_eq!(under_way.outcome(), done());
    assert_eq!(read(&hub, &here), off());
    assert_eq!(fake.calls().len(), calls);
    assert_eq!(read(&hub, &of_codex), done());
    assert_eq!(read(&hub, &mine), done());
    assert_eq!(fake.calls().len(), calls + 2);
}

#[test]
fn off_ends_the_question() {
    let (hub, fake) = hub();
    set(&hub, "write", "ask");
    let (repo, key) = repo(&hub);
    let session = hub.start_in(&hub.agent, repo.to_str().unwrap(), "long");
    let turn_off: [&dyn Fn(); 2] = [&|| set_agent(&hub, &hub.agent, false), &|| {
        set_project(&hub, &key, json!(false));
    }];
    let mut socket = cli(&hub.c);
    for turn_off in turn_off {
        // The first round leaves the agent off.
        set_agent(&hub, &hub.agent, true);
        let call = Call::start(&hub, &session, "jira_write");
        let request = asked(&hub, &session, 1);
        turn_off();
        assert_eq!(call.outcome(), off());
        let events = until(&mut socket, |e| {
            e["type"] == "session.request_closed" && e["data"]["requestId"] == request
        });
        assert_eq!(events.last().unwrap()["data"]["outcome"], "cancelled");
        assert!(questions(&hub, &session).is_empty());
    }
    assert!(fake.calls().is_empty());
}

#[test]
fn on_needs_another_start() {
    let (hub, fake) = hub();
    set_agent(&hub, &hub.agent, false);
    let session = hub.start("");
    set_agent(&hub, &hub.agent, true);
    assert!(service_tools(&hub, &session).is_empty());
    let unknown = Err("Unknown tool: jira_read".to_string());
    assert_eq!(read(&hub, &session), unknown);
    assert!(fake.calls().is_empty());

    hub.end(&session);
    hub.script(json!({}), json!({}), &[&session]);
    let r = hub.post(&session, "resume", "{}");
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(service_tools(&hub, &session), TOOLS);
    assert_eq!(read(&hub, &session), done());
}

#[test]
fn when_the_project_is_not_known() {
    let why = "fatal: detected dubious ownership of abcdefghijklmnopqrstuvwxyz0123456789";
    let (hub, fake) = hub_with_jira(|c| {
        let bin = c.dir.path().join("failing-git");
        fs::create_dir(&bin).unwrap();
        c.git = Some(write_failing_cli(&bin, "git", why, 128).unwrap());
    });
    let lines = || {
        let log = fs::read_to_string(hub.c.data_dir().join("logs/core.log")).unwrap_or_default();
        let line = "not for its project, as git cannot be read: \
                    fatal: detected dubious ownership of [redacted]";
        log.matches(line).count()
    };
    let session = hub.start("");
    assert_eq!(service_tools(&hub, &session), TOOLS);
    assert_eq!(lines(), 0);

    set_project(&hub, "another", json!(false));
    let session = hub.start("");
    assert_eq!(service_tools(&hub, &session), TOOLS);
    assert_eq!(lines(), 1);
    assert_eq!(read(&hub, &session), done());
    set_agent(&hub, &hub.agent, false);
    assert_eq!(read(&hub, &session), off());
    assert!(service_tools(&hub, &hub.start("")).is_empty());
    assert_eq!(fake.calls().len(), 1);
}
