#![cfg(feature = "testing")]

mod common;

use std::fs;
use std::path::Path;

use common::quota::write_email;
use common::{JSON, Resp, TestCore, files_under};
use hub_platform::testing::{write_failing_cli, write_fake_cli};
use serde_json::{Value, json};

const PASSWORD: &str = "pw-Kq7!zR2w";

fn core() -> TestCore {
    let c = common::start();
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
fn add_then_list() {
    let c = core();
    let a = added(&c, "claude", None, " work ");
    let default = c.home().join(".claude");
    assert_eq!(a["name"], "work");
    assert_eq!(a["kind"], "claude");
    assert_eq!(a["kindName"], "Claude Code");
    assert_eq!(a["isDefaultDir"], true);
    assert_eq!(a["dirPath"], path_text(&default));
    assert_eq!(a["status"], "not_signed_in");
    assert_eq!(a["hint"], "Sign in from Agent settings.");
    assert_eq!(a["id"].as_str().unwrap().len(), 26);

    let b = added(&c, "claude", Some("~/.claude-person/"), "Person");
    let person = c.home().join(".claude-person");
    assert_eq!(b["isDefaultDir"], false);
    assert_eq!(b["dirPath"], path_text(&person));
    assert_eq!(b["hint"], "Sign in from Agent settings.");

    let r = get(&c, "/api/agents");
    let agents = r.json()["agents"].as_array().unwrap().clone();
    assert_eq!(agents, [b, a]);
}

#[test]
fn a_default_folder_need_not_exist() {
    let c = common::start();
    c.set_password(PASSWORD);
    for (kind, folder) in [
        ("claude", ".claude"),
        ("agy", ".gemini"),
        ("codex", ".codex"),
    ] {
        write_failing_cli(&c.bin(), kind, "Error: not signed in", 1).unwrap();
        let a = added(&c, kind, None, kind);
        assert_eq!(a["status"], "not_signed_in", "{kind}");
        assert_eq!(a["isDefaultDir"], true, "{kind}");
        let folder = c.home().join(folder);
        assert_eq!(a["dirPath"], path_text(&folder));
        assert!(!folder.exists(), "{kind}");
    }
}

#[test]
fn agents_survive_a_restart() {
    let mut c = core();
    added(&c, "claude", None, "work");
    added(&c, "claude", Some("~/.claude-person"), "person");
    c.restart();
    assert_eq!(names(&c), ["person", "work"]);
}

#[test]
fn without_a_home_folder_only_the_agent_routes_fail() {
    let mut c = core();
    c.no_home = true;
    c.restart();
    for path in ["/api/agents", "/api/agents/scan", "/api/agents/x/account"] {
        let r = get(&c, path);
        assert_eq!(r.status, 500, "{path}");
        assert_eq!(r.code(), "INTERNAL");
    }
    assert_eq!(add(&c, "claude", None, "x").status, 500);
    assert_eq!(get(&c, "/api/agent-kinds").status, 200);
    assert_eq!(c.get("/api/auth/state").status, 200);
    let log = fs::read_to_string(c.data_dir().join("logs").join("core.log")).unwrap();
    assert!(log.contains("Cannot find the home folder."), "{log}");
}

fn default_id(c: &TestCore) -> Value {
    let r = get(c, "/api/agents");
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["defaultAgentId"].clone()
}

#[test]
fn default_agent_is_set_cleared_and_survives_a_restart() {
    let mut c = core();
    let a = added(&c, "claude", None, "work");
    let b = added(&c, "claude", Some("~/.claude-person"), "person");
    assert_eq!(default_id(&c), Value::Null);

    let set = |c: &TestCore, id: &Value| {
        send(
            c,
            "PUT",
            "/api/agents/default",
            &json!({ "id": id }).to_string(),
        )
    };
    let r = set(&c, &a["id"]);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json(), json!({ "defaultAgentId": a["id"] }));
    assert_eq!(default_id(&c), a["id"]);
    assert_eq!(set(&c, &b["id"]).status, 200);
    assert_eq!(default_id(&c), b["id"]);
    c.restart();
    assert_eq!(default_id(&c), b["id"]);

    assert_eq!(set(&c, &Value::Null).status, 200);
    assert_eq!(default_id(&c), Value::Null);

    assert_error(
        &set(&c, &json!("nope")),
        404,
        "NOT_FOUND",
        "Agent not found.",
    );
    assert_eq!(default_id(&c), Value::Null);
    for body in ["{}", r#"{"id": 3}"#, "[]", "x"] {
        let r = send(&c, "PUT", "/api/agents/default", body);
        assert_eq!(r.status, 400, "{body}: {}", r.body);
    }
}

fn account_of(c: &TestCore, agent: &Value) -> Resp {
    get(
        c,
        &format!("/api/agents/{}/account", agent["id"].as_str().unwrap()),
    )
}

fn two_accounts(c: &TestCore) -> (Value, Value) {
    write_email(&c.home().join(".claude.json"), "a@example.com");
    write_email(
        &c.home().join(".claude-person").join(".claude.json"),
        "b@example.com",
    );
    (
        added(c, "claude", None, "work"),
        added(c, "claude", Some("~/.claude-person"), "person"),
    )
}

#[test]
fn account_email_is_read_on_each_request() {
    let c = core();
    let state = c.home().join(".claude.json");
    write_email(&state, "a@example.com");
    let a = added(&c, "claude", None, "work");
    assert_eq!(
        account_of(&c, &a).json(),
        json!({ "email": "a@example.com" })
    );
    write_email(&state, "c@example.com");
    assert_eq!(
        account_of(&c, &a).json(),
        json!({ "email": "c@example.com" })
    );
    fs::write(&state, r#"{"numStartups":3}"#).unwrap();
    let r = account_of(&c, &a);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json(), json!({ "email": null }));
}

#[test]
fn account_email_is_not_logged() {
    let c = core();
    let (work, person) = two_accounts(&c);
    assert_eq!(
        account_of(&c, &work).json(),
        json!({ "email": "a@example.com" })
    );
    assert_eq!(
        account_of(&c, &person).json(),
        json!({ "email": "b@example.com" })
    );
    fs::write(c.home().join(".claude.json"), r#"{"oauthAccount": {"#).unwrap();
    assert_eq!(account_of(&c, &work).json(), json!({ "email": null }));
    for file in files_under(&c.data_dir().join("logs")) {
        let text = String::from_utf8_lossy(&fs::read(&file).unwrap()).into_owned();
        for email in ["a@example.com", "b@example.com"] {
            assert!(!text.contains(email), "{} has {email}", file.display());
        }
    }
}
