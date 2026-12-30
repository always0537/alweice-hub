use std::fs;
use std::path::PathBuf;

pub use hub_base::testing::{PASSWORD, assert_error, send, wait_until};
use hub_platform::testing::write_fake_cli;
use hub_sessions::testing::live as shared;
pub use hub_sessions::testing::live::*;
use serde_json::{Value, json};

use super::TestCore;

pub fn core_with(configure: impl FnOnce(&mut TestCore)) -> TestCore {
    prepared(super::start(), configure)
}

pub fn prepared(mut c: TestCore, configure: impl FnOnce(&mut TestCore)) -> TestCore {
    c.set_password(PASSWORD);
    let claude = c.home().join(".claude");
    fs::create_dir_all(&claude).unwrap();
    fs::write(claude.join(".credentials.json"), "").unwrap();
    fs::create_dir(c.home().join(".claude-off")).unwrap();
    write_fake_cli(&c.bin(), "claude", "1.0 (Claude Code)").unwrap();
    fs::create_dir(work(&c)).unwrap();
    write_script(&c, live(json!({}), json!({})));
    c.hooks_mut().session_script = Some(script_path(&c));
    configure(&mut c);
    c.restart();
    c
}

pub fn core() -> TestCore {
    core_with(|_| {})
}

pub fn script_path(c: &TestCore) -> PathBuf {
    c.dir.path().join("script.json")
}

pub fn log_path(c: &TestCore) -> PathBuf {
    c.dir.path().join("script.log")
}

pub fn write_script(c: &TestCore, mut script: Value) {
    script["log"] = json!(log_path(c));
    fs::write(script_path(c), script.to_string()).unwrap();
}

pub fn calls(c: &TestCore) -> Vec<Value> {
    fs::read_to_string(log_path(c))
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

pub fn call_names(c: &TestCore) -> Vec<String> {
    calls(c)
        .iter()
        .map(|v| v["call"].as_str().unwrap().to_string())
        .collect()
}

pub fn work(c: &TestCore) -> PathBuf {
    c.dir.path().join("work")
}

pub fn work_text(c: &TestCore) -> String {
    work(c).display().to_string()
}

pub fn add_agent(c: &TestCore, dir: Option<&str>, name: &str) -> String {
    shared::add_agent(c, "claude", dir, name)
}

pub fn create(c: &TestCore, agent_id: &str, text: &str) -> Value {
    let body = create_body(agent_id, &work_text(c), text);
    let r = send(c, "POST", "/api/sessions", Some(&body));
    assert_eq!(r.status, 201, "{}", r.body);
    r.json()
}

pub fn background_item(id: &str, kind: &str, stoppable: bool) -> Value {
    json!({"id": id, "kind": kind, "description": format!("Run {id}"), "startedAt": 1,
           "stoppable": stoppable})
}
