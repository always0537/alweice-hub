//! Requests that read `hub.db` and then write it, while another connection is writing (as
//! `alweice-hub password set` does next to a running core): they wait for it instead of failing.

mod common;

use std::time::{Duration, Instant};

use common::live::PASSWORD;
use common::{JSON, Resp, TestCore, sign_in};
use serde_json::json;

/// Well under the 5 s busy timeout.
const HELD: Duration = Duration::from_secs(1);

fn core() -> (TestCore, String) {
    let c = TestCore::start(&[]);
    c.set_password(PASSWORD);
    let cookie = sign_in(&c);
    (c, cookie)
}

/// Sends the request while another connection is in the middle of a write.
fn while_writing(
    c: &TestCore,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> Resp {
    let other = c.db();
    other
        .execute_batch("BEGIN IMMEDIATE; UPDATE hub_meta SET hub_id = hub_id;")
        .unwrap();
    let started = Instant::now();
    let writer = std::thread::spawn(move || {
        std::thread::sleep(HELD);
        other.execute_batch("COMMIT").unwrap();
    });
    let r = c.req(method, path, headers, body);
    let took = started.elapsed();
    writer.join().unwrap();
    assert!(
        took >= HELD,
        "{method} {path} did not wait: {} {}",
        r.status,
        r.body
    );
    r
}

#[test]
fn devices_are_listed_renamed_and_removed() {
    let (c, cookie) = core();
    let r = while_writing(&c, "GET", "/api/devices", &[("Cookie", &cookie)], None);
    assert_eq!(r.status, 200, "{}", r.body);
    let id = r.json()["devices"][0]["id"].as_str().unwrap().to_string();
    let path = format!("/api/devices/{id}");
    let headers = [("Cookie", cookie.as_str()), JSON];
    let body = json!({ "name": "Desk" }).to_string();
    let r = while_writing(&c, "PATCH", &path, &headers, Some(&body));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["name"], "Desk");
    let r = while_writing(
        &c,
        "DELETE",
        &path,
        &[("Cookie", &cookie), JSON],
        Some("{}"),
    );
    assert_eq!(r.status, 204, "{}", r.body);
}

#[test]
fn a_wrong_unlock_is_counted() {
    let (c, cookie) = core();
    let body = json!({ "password": "wrong" }).to_string();
    let r = while_writing(
        &c,
        "POST",
        "/api/unlock",
        &[("Cookie", &cookie), JSON],
        Some(&body),
    );
    assert_eq!(r.status, 401, "{}", r.body);
    assert_eq!(r.code(), "WRONG_PASSWORD");
}

#[test]
fn an_agent_is_added_and_renamed() {
    let (c, _) = core();
    std::fs::create_dir(c.home().join(".claude")).unwrap();
    let bearer = c.bearer();
    let headers = [("Authorization", bearer.as_str()), JSON];
    let body = json!({ "kind": "claude", "dir": null, "name": "Work" }).to_string();
    let r = while_writing(&c, "POST", "/api/agents", &headers, Some(&body));
    assert_eq!(r.status, 201, "{}", r.body);
    let path = format!("/api/agents/{}", r.json()["id"].as_str().unwrap());
    let body = json!({ "name": "Home" }).to_string();
    let r = while_writing(&c, "PATCH", &path, &headers, Some(&body));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["name"], "Home");
}

#[test]
fn the_trash_is_emptied() {
    let (c, cookie) = core();
    let file = c.home().join("a.txt");
    std::fs::write(&file, b"x").unwrap();
    let headers = [("Cookie", cookie.as_str()), JSON];
    let body = json!({ "paths": [file], "forever": false }).to_string();
    let r = c.req("POST", "/api/files/delete", &headers, Some(&body));
    assert_eq!(r.status, 200, "{}", r.body);
    let r = while_writing(&c, "POST", "/api/files/trash/empty", &headers, Some("{}"));
    assert_eq!(r.status, 200, "{}", r.body);
    let left: i64 = c
        .db()
        .query_row("SELECT COUNT(*) FROM trash_items", [], |r| r.get(0))
        .unwrap();
    assert_eq!(left, 0);
}
