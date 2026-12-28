//! The tests of the agent routes that send a `DELETE`: the sessions are what takes an agent off the
//! list. The others are in hub-agents.

mod common;

use std::fs;
use std::path::Path;

use common::{JSON, Resp, TestCore, files_under};
use hub_platform::testing::write_fake_cli;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const PASSWORD: &str = "pw-Kq7!zR2w";

/// A core with a password, `~/.claude` and `~/.claude-person` folders, and a `claude` CLI.
fn core() -> TestCore {
    let c = TestCore::start(&[]);
    c.set_password(PASSWORD);
    fs::create_dir(c.home().join(".claude")).unwrap();
    fs::create_dir(c.home().join(".claude-person")).unwrap();
    write_fake_cli(&c.bin(), "claude", "2.1.337 (Claude Code)").unwrap();
    c
}

fn get(c: &TestCore, path: &str) -> Resp {
    c.req("GET", path, &[("Authorization", &c.bearer())], None)
}

fn send(c: &TestCore, method: &str, path: &str, body: &str) -> Resp {
    c.req(
        method,
        path,
        &[("Authorization", &c.bearer()), JSON],
        Some(body),
    )
}

fn add(c: &TestCore, kind: &str, dir: Option<&str>, name: &str) -> Resp {
    let body = json!({ "kind": kind, "dir": dir, "name": name }).to_string();
    send(c, "POST", "/api/agents", &body)
}

fn added(c: &TestCore, kind: &str, dir: Option<&str>, name: &str) -> Value {
    let r = add(c, kind, dir, name);
    assert_eq!(r.status, 201, "{}", r.body);
    r.json()
}

fn names(c: &TestCore) -> Vec<String> {
    let r = get(c, "/api/agents");
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["agents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["name"].as_str().unwrap().to_string())
        .collect()
}

fn assert_error(r: &Resp, status: u16, code: &str, message: &str) {
    assert_eq!(r.status, status, "{}", r.body);
    assert_eq!(r.code(), code, "{}", r.body);
    assert_eq!(r.json()["error"]["message"], message, "{}", r.body);
}

fn path_text(p: &Path) -> String {
    p.display().to_string()
}

#[test]
fn every_agent_route_needs_sign_in() {
    let c = core();
    for (method, path) in [
        ("GET", "/api/agent-kinds"),
        ("GET", "/api/agents"),
        ("GET", "/api/agents/scan"),
        ("POST", "/api/agents"),
        ("PATCH", "/api/agents/x"),
        ("DELETE", "/api/agents/x"),
        ("PUT", "/api/agents/default"),
        ("GET", "/api/agents/x/account"),
    ] {
        let headers: &[(&str, &str)] = if method == "GET" { &[] } else { &[JSON] };
        let body = (method != "GET").then_some("{}");
        let r = c.req(method, path, headers, body);
        assert_eq!(r.status, 401, "{method} {path}");
        assert_eq!(r.code(), "UNAUTHORIZED");
    }
}

fn hashes(dir: &Path) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = files_under(dir)
        .into_iter()
        .map(|p| {
            let digest = Sha256::digest(fs::read(&p).unwrap());
            let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
            (path_text(&p), hex)
        })
        .collect();
    out.sort();
    out
}

#[test]
fn remove_touches_nothing_in_the_folder() {
    let c = core();
    let person = c.home().join(".claude-person");
    fs::write(person.join(".credentials.json"), "{}").unwrap();
    fs::write(person.join(".claude.json"), r#"{"oauthAccount": {}}"#).unwrap();
    fs::create_dir(person.join("projects")).unwrap();
    fs::write(person.join("projects").join("a.jsonl"), "line\n").unwrap();
    let a = added(&c, "claude", Some(&path_text(&person)), "person");
    assert_eq!(a["status"], "ok");
    assert_eq!(a["hint"], Value::Null);
    let before = hashes(&person);
    assert_eq!(before.len(), 3);

    let path = format!("/api/agents/{}", a["id"].as_str().unwrap());
    let r = c.req(
        "DELETE",
        &path,
        &[("Authorization", &c.bearer()), JSON],
        None,
    );
    assert_eq!(r.status, 204, "{}", r.body);
    assert_eq!(r.body, "");
    assert_eq!(hashes(&person), before);
    assert!(names(&c).is_empty());
    let r = c.req(
        "DELETE",
        &path,
        &[("Authorization", &c.bearer()), JSON],
        None,
    );
    assert_error(&r, 404, "NOT_FOUND", "Agent not found.");
}

#[test]
fn broken_agents_stay_listed_and_can_be_renamed_and_removed() {
    let c = core();
    let a = added(&c, "claude", Some("~/.claude-person"), "person");
    let person = c.home().join(".claude-person");
    fs::remove_dir(&person).unwrap();
    let r = get(&c, "/api/agents");
    let listed = &r.json()["agents"][0];
    assert_eq!(listed["status"], "dir_missing");
    assert_eq!(
        listed["hint"],
        format!(
            "{} no longer exists. Restore it, or remove this agent.",
            path_text(&person)
        )
    );
    // Fixed, then listed again: back to its real state.
    fs::create_dir(&person).unwrap();
    fs::write(person.join(".credentials.json"), "").unwrap();
    assert_eq!(get(&c, "/api/agents").json()["agents"][0]["status"], "ok");

    for entry in fs::read_dir(c.bin()).unwrap() {
        fs::remove_file(entry.unwrap().path()).unwrap();
    }
    let r = get(&c, "/api/agents");
    let listed = &r.json()["agents"][0];
    assert_eq!(listed["status"], "cli_not_found");
    assert_eq!(
        listed["hint"],
        "claude not found on PATH. Install it, then refresh."
    );
    let path = format!("/api/agents/{}", a["id"].as_str().unwrap());
    let r = send(&c, "PATCH", &path, r#"{"name": "renamed"}"#);
    assert_eq!(r.status, 200);
    assert_eq!(r.json()["status"], "cli_not_found");
    let r = c.req(
        "DELETE",
        &path,
        &[("Authorization", &c.bearer()), JSON],
        None,
    );
    assert_eq!(r.status, 204);
}

fn default_id(c: &TestCore) -> Value {
    let r = get(c, "/api/agents");
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["defaultAgentId"].clone()
}

#[test]
fn removing_the_default_agent_leaves_no_default() {
    let c = core();
    let a = added(&c, "claude", None, "work");
    let body = json!({ "id": a["id"] }).to_string();
    assert_eq!(send(&c, "PUT", "/api/agents/default", &body).status, 200);
    let path = format!("/api/agents/{}", a["id"].as_str().unwrap());
    let r = c.req(
        "DELETE",
        &path,
        &[("Authorization", &c.bearer()), JSON],
        None,
    );
    assert_eq!(r.status, 204, "{}", r.body);
    assert_eq!(default_id(&c), Value::Null);
}
