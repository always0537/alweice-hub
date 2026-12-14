//! `/api/machines*` (PRD-33 C5). Most tests need no machine to reach: their machines are rows
//! whose target nobody listens on, so they go offline right after the core starts.

#![cfg(feature = "test-hooks")]

mod common;

use std::net::TcpListener;
use std::time::{Duration, Instant};

use common::{JSON, Resp, TestCore, next, origin, sign_in, try_connect};
use rusqlite::OptionalExtension;
use serde_json::{Value, json};

/// A core with a password and an ssh config of its own holding `ssh_config`.
fn core(ssh_config: &str) -> TestCore {
    let mut c = TestCore::start(&[]);
    c.set_password(common::live::PASSWORD);
    let config = c.dir.path().join("ssh_config");
    std::fs::write(&config, ssh_config).unwrap();
    c.ssh_config = Some(config);
    c.restart();
    c
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// A `machines` row whose target nobody listens on. Takes effect on `restart()`.
fn add_row(c: &TestCore, id: &str, name: &str, created_at: i64) {
    c.db()
        .execute(
            "INSERT INTO machines (id, name, target, host_key_alias, remote_hub_id, dedupe_key,
                                   os, created_at)
             VALUES (?1, ?2, ?3, ?4, NULL, ?5, 'linux', ?6)",
            rusqlite::params![
                id,
                name,
                format!("user@127.0.0.1:{}", free_port()),
                format!("alweice-{id}"),
                format!("pending-{id}"),
                created_at
            ],
        )
        .unwrap();
}

/// A request signed in as the browser: the cookie, and for a write the page's `Origin` and a
/// JSON body.
fn browser(c: &TestCore, cookie: &str, method: &str, path: &str, body: Option<&str>) -> Resp {
    let origin = origin(c);
    let mut headers = vec![("Cookie", cookie)];
    if method != "GET" {
        headers.push(("Origin", &origin));
        headers.push(JSON);
    }
    c.req(method, path, &headers, body)
}

/// The same with the CLI's token.
fn with_token(c: &TestCore, method: &str, path: &str, body: Option<&str>) -> Resp {
    let bearer = c.bearer();
    let mut headers = vec![("Authorization", bearer.as_str())];
    if method != "GET" {
        headers.push(JSON);
    }
    c.req(method, path, &headers, body)
}

#[test]
fn the_list_has_every_machine_oldest_first_and_the_config_hosts() {
    let mut c = core("Host a b\n  User x\nHost *\n  ServerAliveInterval 5\n");
    add_row(&c, "m-new", "new", 20);
    add_row(&c, "m-old", "old", 10);
    c.restart();
    let cookie = sign_in(&c);

    let by_cookie = browser(&c, &cookie, "GET", "/api/machines", None);
    assert_eq!(by_cookie.status, 200, "{}", by_cookie.body);
    let by_token = with_token(&c, "GET", "/api/machines", None);
    assert_eq!(by_token.status, 200, "{}", by_token.body);
    for body in [by_cookie.json(), by_token.json()] {
        assert_eq!(body["configHosts"], serde_json::json!(["a", "b"]));
        let list = body["machines"].as_array().unwrap();
        let ids: Vec<&str> = list.iter().map(|m| m["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["m-old", "m-new"]);
        for m in list {
            let mut keys: Vec<&str> = m.as_object().unwrap().keys().map(String::as_str).collect();
            keys.sort_unstable();
            assert_eq!(
                keys,
                [
                    "actions",
                    "compatible",
                    "id",
                    "name",
                    "os",
                    "reason",
                    "remoteApi",
                    "remoteVersion",
                    "state",
                    "target",
                    "warnings"
                ]
            );
        }
        assert_eq!(list[0]["name"], "old");
        assert_eq!(list[0]["os"], "linux");
    }
}

#[test]
fn no_machines_is_an_empty_list() {
    let c = core("Host dev-box\n");
    let cookie = sign_in(&c);
    let r = browser(&c, &cookie, "GET", "/api/machines", None);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(
        r.json(),
        serde_json::json!({"machines": [], "configHosts": ["dev-box"]})
    );
}

fn machines(c: &TestCore) -> Value {
    let r = with_token(c, "GET", "/api/machines", None);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()
}

fn listed(c: &TestCore, id: &str) -> Option<Value> {
    machines(c)["machines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == id)
        .cloned()
}

/// Waits until every machine has gone offline after the start (it then has a reason).
fn wait_offline(c: &TestCore) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let list = machines(c);
        let all = list["machines"].as_array().unwrap();
        if all
            .iter()
            .all(|m| m["state"] == "offline" && !m["reason"].is_null())
        {
            return;
        }
        assert!(Instant::now() < deadline, "not offline: {list}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// A core with machine `m` (named `box`), offline.
fn core_with_machine() -> TestCore {
    let mut c = core("");
    add_row(&c, "m", "box", 1);
    c.restart();
    wait_offline(&c);
    c
}

fn db_name(c: &TestCore, id: &str) -> Option<String> {
    c.db()
        .query_row("SELECT name FROM machines WHERE id = ?1", [id], |r| {
            r.get(0)
        })
        .optional()
        .unwrap()
}

/// Every event from the start of this run up to and with the first of `kind`.
fn events_until(c: &TestCore, kind: &str) -> Vec<Value> {
    let mut socket = try_connect(c, "since=0", &[("Authorization", &c.bearer())]).unwrap();
    assert_eq!(next(&mut socket)["type"], "hello");
    let mut events = Vec::new();
    loop {
        let event = next(&mut socket);
        let done = event["type"] == kind;
        events.push(event);
        if done {
            return events;
        }
    }
}

fn of_type<'a>(events: &'a [Value], kind: &str) -> Vec<&'a Value> {
    events.iter().filter(|e| e["type"] == kind).collect()
}

#[test]
fn renaming_takes_a_browser() {
    let c = core_with_machine();
    let r = with_token(&c, "PATCH", "/api/machines/m", Some(r#"{"name":"gpu"}"#));
    assert_eq!(
        (r.status, r.code()),
        (403, "BROWSER_ONLY".into()),
        "{}",
        r.body
    );
    assert_eq!(db_name(&c, "m").as_deref(), Some("box"));
    assert_eq!(listed(&c, "m").unwrap()["name"], "box");
}

#[test]
fn renaming_a_machine_not_on_the_list_is_machine_not_found() {
    let c = core_with_machine();
    let cookie = sign_in(&c);
    let r = browser(
        &c,
        &cookie,
        "PATCH",
        "/api/machines/nope",
        Some(r#"{"name":"gpu"}"#),
    );
    assert_eq!(
        (r.status, r.code()),
        (404, "MACHINE_NOT_FOUND".into()),
        "{}",
        r.body
    );
}

#[test]
fn renaming_changes_the_name_and_says_so() {
    let c = core_with_machine();
    let before = listed(&c, "m").unwrap();
    let cookie = sign_in(&c);
    let r = browser(
        &c,
        &cookie,
        "PATCH",
        "/api/machines/m",
        Some(r#"{"name":"  gpu  "}"#),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    let mut expected = before.clone();
    expected["name"] = "gpu".into();
    assert_eq!(r.json(), expected);
    assert_eq!(db_name(&c, "m").as_deref(), Some("gpu"));
    assert_eq!(listed(&c, "m").unwrap(), expected);
    let m = c
        .machines()
        .list()
        .into_iter()
        .find(|v| v.id == "m")
        .unwrap();
    assert_eq!(m.name, "gpu");

    let events = events_until(&c, "machine.renamed");
    let renamed = events.last().unwrap();
    assert_eq!(renamed["machine"], "local");
    assert_eq!(renamed["session"], Value::Null);
    assert_eq!(renamed["data"], json!({"id": "m", "name": "gpu"}));
    // Only the start's: connecting, then offline.
    let states: Vec<&Value> = of_type(&events, "machine.state")
        .into_iter()
        .map(|e| &e["data"]["state"])
        .collect();
    assert_eq!(states, [&json!("connecting"), &json!("offline")]);
}

#[test]
fn a_bad_name_changes_nothing() {
    let c = core_with_machine();
    let cookie = sign_in(&c);
    let long = json!({ "name": "a".repeat(41) }).to_string();
    for body in [r#"{"name":"   "}"#, long.as_str(), r#"{"name":5}"#] {
        let r = browser(&c, &cookie, "PATCH", "/api/machines/m", Some(body));
        assert_eq!((r.status, r.code()), (400, "INVALID_NAME".into()), "{body}");
        assert_eq!(
            r.json()["error"]["message"],
            "A machine name is 1 to 40 characters."
        );
    }
    assert_eq!(db_name(&c, "m").as_deref(), Some("box"));
    assert_eq!(listed(&c, "m").unwrap()["name"], "box");
}
