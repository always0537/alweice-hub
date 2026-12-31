#![cfg(feature = "testing")]

mod common;

use std::fs;
use std::path::Path;

use common::quota::write_email;
use common::{JSON, Resp, TestCore, files_under};
use hub_platform::testing::write_fake_cli;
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
