#![cfg(feature = "testing")]

mod common;

use std::fs;

use common::live::*;
use common::{TestCore, sign_in};
use serde_json::{Value, json};

fn path_of(agent_id: &str) -> String {
    format!("/api/agents/{agent_id}/recent-folders")
}

fn folders(c: &TestCore, agent_id: &str) -> Vec<String> {
    let r = get(c, &path_of(agent_id));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.header("content-type"), Some("application/json"));
    r.json()["folders"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap().to_string())
        .collect()
}

fn folder(c: &TestCore, name: &str) -> String {
    let dir = work(c).join(name);
    fs::create_dir_all(&dir).unwrap();
    dir.display().to_string()
}

fn any_script() -> Value {
    live(json!({"agentSessionId": null}), json!({}))
}

#[cfg(windows)]
fn script_with_existing(ids: &[String]) -> Value {
    let mut s = any_script();
    s["existing"] = ids
        .iter()
        .map(|id| json!({"agentSessionId": id, "title": id, "updatedAt": null}))
        .collect();
    s
}

#[cfg(windows)]
fn session_id(i: usize) -> String {
    format!("8f1c2a4e-0000-4000-8000-{i:012}")
}

fn start_in(c: &TestCore, agent_id: &str, cwd: &str) -> Value {
    let r = send(
        c,
        "POST",
        "/api/sessions",
        Some(&create_body(agent_id, cwd, "")),
    );
    assert_eq!(r.status, 201, "{}", r.body);
    r.json()
}

#[cfg(windows)]
fn import_body(agent_id: &str, agent_session_id: &str, cwd: &str) -> String {
    json!({ "agentId": agent_id, "agentSessionId": agent_session_id, "cwd": cwd }).to_string()
}

#[cfg(windows)]
fn add_in(c: &TestCore, agent_id: &str, agent_session_id: &str, cwd: &str) -> Value {
    let body = import_body(agent_id, agent_session_id, cwd);
    let r = send(c, "POST", "/api/sessions/import", Some(&body));
    assert_eq!(r.status, 201, "{}", r.body);
    r.json()
}

fn cwd(session: &Value) -> String {
    session["cwd"].as_str().unwrap().to_string()
}

fn add_two(c: &TestCore) -> String {
    let dir = c.home().join(".claude-two");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(".credentials.json"), "").unwrap();
    add_agent(c, Some(&dir.display().to_string()), "Two")
}

fn resumable_script(agent_sessions: &[&Value]) -> Value {
    let mut script = any_script();
    let mut history = serde_json::Map::new();
    for s in agent_sessions {
        history.insert(s.as_str().unwrap().to_string(), json!({"items": []}));
    }
    script["history"] = Value::Object(history);
    script
}

#[test]
fn prompts_and_resumes_do_not_count() {
    let c = core();
    write_script(&c, resumable_script(&[]));
    let agent = add_agent(&c, None, "Work");
    let session_a = start_in(&c, &agent, &folder(&c, "a"));
    let a = cwd(&session_a);
    let id = session_a["id"].as_str().unwrap().to_string();
    write_script(&c, resumable_script(&[&session_a["agentSessionId"]]));
    let b = cwd(&start_in(&c, &agent, &folder(&c, "b")));
    let expected = vec![b, a];
    assert_eq!(folders(&c, &agent), expected);

    let r = send(
        &c,
        "POST",
        &format!("/api/sessions/{id}/prompts"),
        Some(r#"{"text":"hi"}"#),
    );
    assert_eq!(r.status, 202, "{}", r.body);
    assert_eq!(folders(&c, &agent), expected);

    let r = send(&c, "POST", &format!("/api/sessions/{id}/end"), Some("{}"));
    assert_eq!(r.status, 202, "{}", r.body);
    wait_until("the session to end", || {
        list(&c)
            .iter()
            .any(|s| s["id"] == id.as_str() && s["state"] == "ended")
    });
    assert_eq!(folders(&c, &agent), expected);

    let r = send(
        &c,
        "POST",
        &format!("/api/sessions/{id}/resume"),
        Some("{}"),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(folders(&c, &agent), expected);
}

#[test]
fn recent_folders_need_sign_in_and_unlocked() {
    let c = core_with(|c| c.base_hooks_mut().lock_idle_secs = Some(6));
    let agent = add_agent(&c, None, "Work");
    let path = path_of(&agent);

    let r = c.req("GET", &path, &[], None);
    assert_eq!(r.status, 401, "{}", r.body);
    assert_eq!(r.code(), "UNAUTHORIZED");

    let r = c.req(
        "GET",
        &path,
        &[("Host", "evil.example"), ("Authorization", &c.bearer())],
        None,
    );
    assert_eq!(r.status, 421, "{}", r.body);
    assert_eq!(r.code(), "BAD_HOST");

    let cookie = sign_in(&c);
    let r = c.req("GET", &path, &[("Cookie", &cookie)], None);
    assert_eq!(r.status, 200, "{}", r.body);
    c.clock.advance(6);
    let r = c.req("GET", &path, &[("Cookie", &cookie)], None);
    assert_eq!(r.status, 423, "{}", r.body);
    assert_eq!(r.code(), "LOCKED");
    assert_eq!(r.json()["error"]["message"], "The Hub is locked.");
}

/// Windows tells folders apart without case.
#[cfg(windows)]
#[test]
fn case_only_differences_are_one_folder() {
    let c = core();
    write_script(&c, script_with_existing(&[session_id(1), session_id(2)]));
    let agent = add_agent(&c, None, "Work");
    add_in(&c, &agent, &session_id(1), &work_text(&c).to_uppercase());
    let last = cwd(&add_in(
        &c,
        &agent,
        &session_id(2),
        &work_text(&c).to_lowercase(),
    ));
    assert_eq!(folders(&c, &agent), [last]);
}

fn used_of(c: &TestCore, agent_id: &str) -> Vec<i64> {
    let r = get(c, &path_of(agent_id));
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["folders"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["used"].as_i64().unwrap())
        .collect()
}

#[test]
fn each_folder_has_a_number_that_orders_every_agent_together() {
    let c = core();
    write_script(&c, any_script());
    let work_agent = add_agent(&c, None, "Work");
    let two = add_two(&c);
    start_in(&c, &work_agent, &folder(&c, "a"));
    start_in(&c, &two, &folder(&c, "c"));
    start_in(&c, &work_agent, &folder(&c, "b"));

    let work = used_of(&c, &work_agent);
    let other = used_of(&c, &two);
    assert_eq!(work.len(), 2);
    assert_eq!(other.len(), 1);
    assert!(work[0] > other[0], "{work:?} {other:?}");
    assert!(other[0] > work[1], "{work:?} {other:?}");
}
