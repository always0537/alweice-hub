#![cfg(feature = "testing")]

mod common;

use std::fs;
use std::path::PathBuf;

use common::{JSON, Resp, START, TestCore};
use hub_platform::testing::write_fake_cli;
use serde_json::{Value, json};

const PASSWORD: &str = "pw-Kq7!zR2w";

const S1: &str = "8f1c2a4e-0000-4000-8000-000000000001";
const S2: &str = "8f1c2a4e-0000-4000-8000-000000000002";
const S3: &str = "8f1c2a4e-0000-4000-8000-000000000003";
const S4: &str = "8f1c2a4e-0000-4000-8000-000000000004";

fn core() -> TestCore {
    let mut c = common::start();
    c.set_password(PASSWORD);
    sign_in(&c, ".claude");
    fs::create_dir(c.home().join(".claude-off")).unwrap();
    write_fake_cli(&c.bin(), "claude", "1.0 (Claude Code)").unwrap();
    fs::create_dir(work(&c)).unwrap();
    write_script(&c, &script());
    c.hooks_mut().session_script = Some(script_path(&c));
    c.restart();
    c
}

fn sign_in(c: &TestCore, folder: &str) {
    let dir = c.home().join(folder);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(".credentials.json"), "").unwrap();
}

fn script_path(c: &TestCore) -> PathBuf {
    c.dir.path().join("script.json")
}

fn write_script(c: &TestCore, script: &Value) {
    fs::write(script_path(c), script.to_string()).unwrap();
}

fn script() -> Value {
    json!({
        "existing": [
            {"agentSessionId": S1, "title": "First", "updatedAt": START + 10},
            {"agentSessionId": S2, "title": "Second", "updatedAt": START + 30},
            {"agentSessionId": S3, "title": "Third", "updatedAt": null},
            {"agentSessionId": S4, "title": "Fourth", "updatedAt": START + 20},
        ],
        "history": {
            S1: {
                "items": [{"type": "user", "text": "hi"}, {"type": "assistant", "text": "hello"}],
                "title": "First, renamed",
                "updatedAt": START + 100,
            },
        },
    })
}

fn work(c: &TestCore) -> PathBuf {
    c.dir.path().join("work")
}

fn work_text(c: &TestCore) -> String {
    work(c).display().to_string()
}

fn get(c: &TestCore, path: &str) -> Resp {
    c.req("GET", path, &[("Authorization", &c.bearer())], None)
}

fn send(c: &TestCore, method: &str, path: &str, body: Option<&str>) -> Resp {
    c.req(method, path, &[("Authorization", &c.bearer()), JSON], body)
}

fn add_agent(c: &TestCore, dir: Option<&str>, name: &str) -> String {
    let body = json!({ "kind": "claude", "dir": dir, "name": name }).to_string();
    let r = send(c, "POST", "/api/agents", Some(&body));
    assert_eq!(r.status, 201, "{}", r.body);
    r.json()["id"].as_str().unwrap().to_string()
}

fn encode(value: &str) -> String {
    value
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

fn existing_path(agent_id: &str, cwd: &str) -> String {
    format!(
        "/api/agents/{agent_id}/existing-sessions?cwd={}",
        encode(cwd)
    )
}

fn import_body(agent_id: &str, agent_session_id: &str, cwd: &str) -> String {
    json!({ "agentId": agent_id, "agentSessionId": agent_session_id, "cwd": cwd }).to_string()
}

fn import(c: &TestCore, agent_id: &str, agent_session_id: &str) -> Resp {
    let body = import_body(agent_id, agent_session_id, &work_text(c));
    send(c, "POST", "/api/sessions/import", Some(&body))
}

fn imported(c: &TestCore, agent_id: &str, agent_session_id: &str) -> Value {
    let r = import(c, agent_id, agent_session_id);
    assert_eq!(r.status, 201, "{}", r.body);
    r.json()
}

fn list(c: &TestCore) -> Vec<Value> {
    let r = get(c, "/api/sessions");
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["sessions"].as_array().unwrap().clone()
}

fn without_folder(v: impl Into<Value>) -> Value {
    let mut v = v.into();
    match &mut v {
        Value::Array(items) => {
            for item in items {
                *item = without_folder(item.take());
            }
        }
        Value::Object(map) => {
            map.remove("folder");
            if let Some(session) = map.get_mut("session") {
                *session = without_folder(session.take());
            }
        }
        _ => {}
    }
    v
}

fn log_path(c: &TestCore) -> PathBuf {
    c.dir.path().join("script.log")
}

fn logged(c: &TestCore, name: &str) -> usize {
    fs::read_to_string(log_path(c))
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|call| call["call"] == name)
        .count()
}

fn running(c: &TestCore, agent_id: &str) -> String {
    let mut script = script();
    script["log"] = json!(log_path(c));
    script["live"] = json!({"listExisting": {"reply": "ok", "existing": [
        {"agentSessionId": S1, "title": "Live first", "updatedAt": START + 1},
        {"agentSessionId": S2, "title": "Live second", "updatedAt": START + 2},
    ]}});
    write_script(c, &script);
    let body = json!({"agentId": agent_id, "cwd": work_text(c), "text": ""}).to_string();
    let r = send(c, "POST", "/api/sessions", Some(&body));
    assert_eq!(r.status, 201, "{}", r.body);
    r.json()["id"].as_str().unwrap().to_string()
}

fn import_body_with(agent_id: &str, agent_session_id: &str, cwd: &str, session: Value) -> String {
    let body = import_body(agent_id, agent_session_id, cwd);
    let mut body: Value = serde_json::from_str(&body).unwrap();
    body["session"] = session;
    body.to_string()
}

#[test]
fn import_a_session() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    let r = import(&c, &agent, S2);
    assert_eq!(r.status, 201, "{}", r.body);
    let v = r.json();
    assert_eq!(v["agentId"], agent.as_str());
    assert_eq!(v["agentSessionId"], S2);
    assert_eq!(v["title"], "Second");
    assert_eq!(v["updatedAt"], START + 30);
    assert_eq!(v["id"].as_str().unwrap().len(), 26);
    assert_eq!(without_folder(list(&c)), without_folder(vec![v]));
}

#[test]
fn session_writes_need_sign_in_and_same_origin() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    let session = imported(&c, &agent, S1);
    let id = running(&c, &agent);
    let before = without_folder(list(&c));
    let body = import_body_with(&agent, S2, &work_text(&c), json!(id));
    let writes = [
        ("POST", "/api/sessions/import".to_string()),
        (
            "DELETE",
            format!("/api/sessions/{}", session["id"].as_str().unwrap()),
        ),
        ("DELETE", format!("/api/agents/{agent}")),
    ];
    for (method, path) in &writes {
        let body = (*method == "POST").then_some(body.as_str());
        let r = c.req(method, path, &[JSON], body);
        assert_eq!(r.status, 401, "{method} {path}: {}", r.body);
        assert_eq!(r.code(), "UNAUTHORIZED");

        let r = c.req(
            method,
            path,
            &[JSON, ("Origin", "http://evil.example")],
            body,
        );
        assert_eq!(r.status, 403, "{method} {path}: {}", r.body);
        assert_eq!(r.code(), "CROSS_SITE");

        let r = c.req(method, path, &[("Authorization", &c.bearer())], body);
        assert_eq!(r.status, 415, "{method} {path}: {}", r.body);
    }
    assert_eq!(without_folder(list(&c)), before);
    assert_eq!(logged(&c, "live_list_existing"), 0);
}

#[test]
fn session_reads_need_sign_in_and_the_right_host() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    let session = imported(&c, &agent, S1);
    let reads = [
        "/api/sessions".to_string(),
        format!("/api/sessions/{}/items", session["id"].as_str().unwrap()),
        existing_path(&agent, &work_text(&c)),
        format!(
            "{}&session={}",
            existing_path(&agent, &work_text(&c)),
            running(&c, &agent)
        ),
    ];
    for path in &reads {
        let r = c.req("GET", path, &[], None);
        assert_eq!(r.status, 401, "{path}: {}", r.body);
        assert_eq!(r.code(), "UNAUTHORIZED");
        for title in ["First", "Second", "Live first", "Live second"] {
            assert!(!r.body.contains(title), "{path}: {}", r.body);
        }

        let r = c.req(
            "GET",
            path,
            &[("Host", "evil.example"), ("Authorization", &c.bearer())],
            None,
        );
        assert_eq!(r.status, 421, "{path}: {}", r.body);
        assert_eq!(r.code(), "BAD_HOST");
    }
    assert_eq!(logged(&c, "live_list_existing"), 0);
}
