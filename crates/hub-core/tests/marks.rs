//! The session marks over real HTTP: pinning, marking a result seen, and the marks surviving a
//! restart. Every agent runs on the script driver (`TestCore::session_script`), never on a real
//! CLI. Which `session.patch` goes out is tested in `src/sessions/marks/tests.rs`.

#![cfg(feature = "test-hooks")]

mod common;

use common::live::*;
use common::{JSON, START, TestCore};
use serde_json::{Value, json};

fn pin_path(id: &str) -> String {
    format!("/api/sessions/{id}/pin")
}

fn seen_path(id: &str) -> String {
    format!("/api/sessions/{id}/seen")
}

/// The session `id` of `GET /api/sessions`.
fn listed(c: &TestCore, id: &str) -> Value {
    list(c)
        .into_iter()
        .find(|s| s["id"] == id)
        .unwrap_or_else(|| panic!("{id} is not listed"))
}

/// A script whose sessions each get a new agent id; prompts make turns with `steps`.
fn new_ids(steps: Value) -> Value {
    live(json!({"agentSessionId": null}), on_prompt(steps))
}

/// A session whose turn ended with an error: its `attention` is `failed`.
fn failed_session(c: &TestCore, agent: &str) -> String {
    write_script(
        c,
        new_ids(json!([ev(
            "turn_ended",
            json!({"reason": "error", "message": "boom"})
        )])),
    );
    let id = create(c, agent, "go")["id"].as_str().unwrap().to_string();
    wait_until("attention failed", || {
        listed(c, &id)["attention"] == "failed"
    });
    id
}

#[test]
fn pin_route() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    let id = create(&c, &agent, "hi")["id"].as_str().unwrap().to_string();
    let path = pin_path(&id);

    let r = send(&c, "PUT", &path, Some(r#"{"pinned":true}"#));
    assert_eq!(r.status, 200, "{}", r.body);
    let pinned = r.json();
    assert_eq!(pinned["id"], id.as_str());
    assert_eq!(pinned["pinnedAt"], START);
    assert_eq!(listed(&c, &id)["pinnedAt"], START);

    // Pinned again later: it keeps its time.
    c.clock.advance(10);
    let r = send(&c, "PUT", &path, Some(r#"{"pinned":true}"#));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["pinnedAt"], START);

    for _ in 0..2 {
        let r = send(&c, "PUT", &path, Some(r#"{"pinned":false}"#));
        assert_eq!(r.status, 200, "{}", r.body);
        assert_eq!(r.json()["id"], id.as_str());
        assert_eq!(r.json()["pinnedAt"], Value::Null);
        assert_eq!(listed(&c, &id)["pinnedAt"], Value::Null);
    }
}

#[test]
fn pin_route_errors() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    let id = create(&c, &agent, "hi")["id"].as_str().unwrap().to_string();
    let path = pin_path(&id);
    for body in [
        "{}",
        r#"{"pinned":"yes"}"#,
        r#"{"pinned":1}"#,
        r#"{"pinned":null}"#,
    ] {
        let r = send(&c, "PUT", &path, Some(body));
        assert_error(&r, 400, "BAD_REQUEST", "\"pinned\" must be true or false.");
    }
    for body in ["[]", "true", "not json"] {
        let r = send(&c, "PUT", &path, Some(body));
        assert_error(&r, 400, "BAD_REQUEST", "The body must be a JSON object.");
    }
    let r = send(
        &c,
        "PUT",
        &pin_path("01JF9Q0000000000000000000"),
        Some(r#"{"pinned":true}"#),
    );
    assert_error(&r, 404, "SESSION_NOT_FOUND", "Session not found.");
    assert_eq!(listed(&c, &id)["pinnedAt"], Value::Null);
}

#[test]
fn seen_route() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    let id = failed_session(&c, &agent);
    for _ in 0..2 {
        let r = send(&c, "POST", &seen_path(&id), Some("{}"));
        assert_eq!(r.status, 204, "{}", r.body);
        assert_eq!(r.body, "");
        assert_eq!(listed(&c, &id)["attention"], Value::Null);
    }
}

#[test]
fn seen_route_errors() {
    let c = core();
    let r = send(
        &c,
        "POST",
        &seen_path("01JF9Q0000000000000000000"),
        Some("{}"),
    );
    assert_error(&r, 404, "SESSION_NOT_FOUND", "Session not found.");
    let r = send(
        &c,
        "POST",
        &seen_path("01JF9Q0000000000000000000"),
        Some("[]"),
    );
    assert_error(&r, 400, "BAD_REQUEST", "The body must be a JSON object.");
}

#[test]
fn marks_need_sign_in_and_same_origin() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    let id = failed_session(&c, &agent);
    let before = listed(&c, &id);
    let writes = [
        ("PUT", pin_path(&id), r#"{"pinned":true}"#),
        ("POST", seen_path(&id), "{}"),
    ];
    for (method, path, body) in &writes {
        let r = c.req(method, path, &[JSON], Some(body));
        assert_eq!(r.status, 401, "{method} {path}: {}", r.body);
        assert_eq!(r.code(), "UNAUTHORIZED");

        let r = c.req(
            method,
            path,
            &[JSON, ("Origin", "http://evil.example")],
            Some(body),
        );
        assert_eq!(r.status, 403, "{method} {path}: {}", r.body);
        assert_eq!(r.code(), "CROSS_SITE");

        let r = c.req(method, path, &[("Authorization", &c.bearer())], Some(body));
        assert_eq!(r.status, 415, "{method} {path}: {}", r.body);
    }
    // Nothing got through.
    let after = listed(&c, &id);
    for key in ["attention", "pinnedAt", "lastSentAt"] {
        assert_eq!(after[key], before[key], "{key}");
    }
    assert_eq!(after["attention"], "failed");
    assert_eq!(after["pinnedAt"], Value::Null);
}

#[test]
fn marks_survive_a_restart() {
    let mut c = core();
    let agent = add_agent(&c, None, "Work");
    write_script(&c, new_ids(json!([turn_done()])));
    let pinned = create(&c, &agent, "hi")["id"].as_str().unwrap().to_string();
    let r = send(&c, "PUT", &pin_path(&pinned), Some(r#"{"pinned":true}"#));
    assert_eq!(r.status, 200, "{}", r.body);
    c.clock.advance(5);
    let failed = failed_session(&c, &agent);

    c.restart();
    let first = listed(&c, &pinned);
    assert_eq!(first["state"], "ended");
    assert_eq!(first["pinnedAt"], START);
    assert_eq!(first["lastSentAt"], START);
    let second = listed(&c, &failed);
    assert_eq!(second["attention"], "failed");
    assert_eq!(second["pinnedAt"], Value::Null);
    assert_eq!(second["lastSentAt"], START + 5);
}
