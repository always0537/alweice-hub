#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::Path;

use common::live::work_text;
use common::messages::Hub;
use common::plugins::default_dir;
use common::services::{Call, hub_with_jira, other_claude, repo, switch};
use hub_platform::testing::write_fake_cli;
use hub_services::testing::{FakeService, Step};
use serde_json::{Value, json};

const OFF: &str = "The user turned Jira off for this session in Alweice Hub.";

fn hub() -> (Hub, FakeService) {
    hub_with_jira(|_| {})
}

fn set_agent(hub: &Hub, agent: &str, on: bool) {
    switch(hub, json!({ "machine": "local", "agent": agent, "on": on }));
}

fn set_project(hub: &Hub, project: &str, on: Value) {
    let body = json!({ "machine": "local", "project": project, "kind": "claude", "on": on });
    switch(hub, body);
}

fn codex(hub: &Hub) -> String {
    write_fake_cli(&hub.c.bin(), "codex", "1.0.0").unwrap();
    let dir = default_dir(&hub.c, "codex");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("auth.json"), "").unwrap();
    hub_sessions::testing::live::add_agent(&hub.c, "codex", None, "Codex")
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
