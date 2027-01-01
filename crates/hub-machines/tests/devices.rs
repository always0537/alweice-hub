#![cfg(feature = "testing")]

mod common;

use common::live::PASSWORD;
use common::{JSON, Resp, START, TestCore, sign_in};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const CHROME_WINDOWS: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

fn core() -> TestCore {
    let c = common::start();
    c.set_password(PASSWORD);
    c
}

fn sign_in_as(c: &TestCore, user_agent: &str) -> String {
    let body = json!({ "password": PASSWORD }).to_string();
    let r = c.req(
        "POST",
        "/api/auth/login",
        &[JSON, ("User-Agent", user_agent)],
        Some(&body),
    );
    assert_eq!(r.status, 204, "{}", r.body);
    r.header("set-cookie")
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string()
}

fn with_cookie(c: &TestCore, method: &str, path: &str, cookie: &str) -> Resp {
    with_cookie_as(c, method, path, cookie, None)
}

fn with_cookie_as(
    c: &TestCore,
    method: &str,
    path: &str,
    cookie: &str,
    user_agent: Option<&str>,
) -> Resp {
    let mut headers = vec![("Cookie", cookie)];
    if method != "GET" {
        headers.push(JSON);
    }
    if let Some(ua) = user_agent {
        headers.push(("User-Agent", ua));
    }
    c.req(method, path, &headers, (method != "GET").then_some("{}"))
}

fn devices(c: &TestCore, cookie: &str) -> Vec<Value> {
    let r = with_cookie(c, "GET", "/api/devices", cookie);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["devices"].as_array().unwrap().clone()
}

fn device_id(c: &TestCore, cookie: &str) -> String {
    c.db()
        .query_row(
            "SELECT device_id FROM login_sessions WHERE id_hash = ?1",
            [id_hash(cookie)],
            |r| r.get(0),
        )
        .unwrap()
}

fn id_hash(cookie: &str) -> String {
    let value = cookie.split_once('=').unwrap().1;
    Sha256::digest(value.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn assert_error(r: &Resp, status: u16, code: &str, message: &str) {
    assert_eq!(r.status, status, "{}", r.body);
    assert_eq!(r.code(), code);
    assert_eq!(r.json()["error"]["message"], message);
}

fn rename(c: &TestCore, cookie: &str, id: &str, body: &str) -> Resp {
    c.req(
        "PATCH",
        &format!("/api/devices/{id}"),
        &[("Cookie", cookie), JSON],
        Some(body),
    )
}

fn stored_name(c: &TestCore, id: &str) -> Option<String> {
    c.db()
        .query_row(
            "SELECT name FROM login_sessions WHERE device_id = ?1",
            [id],
            |r| r.get(0),
        )
        .unwrap()
}

#[test]
fn renames_a_device() {
    let c = core();
    let this = sign_in_as(&c, CHROME_WINDOWS);
    let id = device_id(&c, &this);
    let r = rename(&c, &this, &id, r#"{"name":"  My laptop  "}"#);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(
        r.json(),
        json!({
            "id": id,
            "name": "My laptop",
            "thisDevice": true,
            "state": "in_use",
            "lastUsedAt": START,
            "passkey": false,
            "notifications": false,
        })
    );
    assert_eq!(stored_name(&c, &id).as_deref(), Some("My laptop"));
    assert_eq!(devices(&c, &this)[0]["name"], "My laptop");
}

fn remove(c: &TestCore, cookie: &str, id: &str) -> Resp {
    c.req(
        "DELETE",
        &format!("/api/devices/{id}"),
        &[("Cookie", cookie), JSON],
        None,
    )
}

fn rows_of(c: &TestCore, id: &str) -> i64 {
    c.db()
        .query_row(
            "SELECT count(*) FROM login_sessions WHERE device_id = ?1",
            [id],
            |r| r.get(0),
        )
        .unwrap()
}

#[cfg(feature = "test-hooks")]
#[test]
fn removing_closes_its_socket_with_4401() {
    use std::time::{Duration, Instant};
    use tokio_tungstenite::tungstenite::Message;

    let mut c = core();
    c.base_hooks_mut().events_ping = Some(Duration::from_secs(60));
    c.restart();
    let this = sign_in(&c);
    let b = sign_in(&c);
    let origin = common::origin(&c);
    let mut socket = common::try_connect(&c, "since=0", &[("Cookie", &b), ("Origin", &origin)])
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(common::next(&mut socket)["type"], "hello");

    let r = remove(&c, &this, &device_id(&c, &b));
    assert_eq!(r.status, 204, "{}", r.body);
    let start = Instant::now();
    let code: u16 = loop {
        match common::read_message(&mut socket) {
            Ok(Message::Close(frame)) => break frame.map_or(0, |f| f.code.into()),
            Ok(_) => {}
            Err(e) => panic!("no close frame: {e}"),
        }
    };
    assert_eq!(code, hub_machines::events::SIGNED_OUT);
    assert!(
        start.elapsed() < Duration::from_secs(1),
        "{:?}",
        start.elapsed()
    );
}

#[test]
fn removing_is_browser_only() {
    let c = core();
    let this = sign_in(&c);
    let id = device_id(&c, &this);
    let bearer = c.bearer();
    let r = c.req(
        "DELETE",
        &format!("/api/devices/{id}"),
        &[("Authorization", &bearer), JSON],
        None,
    );
    assert_error(
        &r,
        403,
        "BROWSER_ONLY",
        "This is only for a signed-in browser.",
    );
    assert_eq!(rows_of(&c, &id), 1);
}
