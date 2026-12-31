#![cfg(feature = "testing")]

mod common;

use std::sync::Arc;

use common::machines::{connect_route, connect_to, route_to, state_events, states_of};
use common::remote::{Answer, FakeRemote, fake_remote};
use common::{JSON, TestCore};
use hub_machines::machines::{MachineState, Reason, Route};
use serde_json::json;

fn bearer(c: &TestCore) -> (&'static str, String) {
    ("Authorization", c.bearer())
}

fn get(c: &TestCore, path: &str) -> common::Resp {
    let (k, v) = bearer(c);
    c.req("GET", path, &[(k, &v)], None)
}

fn post(c: &TestCore, path: &str, body: &str) -> common::Resp {
    let (k, v) = bearer(c);
    c.req("POST", path, &[(k, &v), JSON], Some(body))
}

#[test]
fn this_cores_sign_in_comes_first() {
    let a = common::start();
    let b = common::start();
    connect_to(&a, "m1", &b);
    let r = a.get("/api/machines/m1/api/hub");
    assert_eq!((r.status, r.code().as_str()), (403, "NO_PASSWORD"));
    a.set_password(common::live::PASSWORD);
    let r = a.get("/api/machines/m1/api/hub");
    assert_eq!((r.status, r.code().as_str()), (401, "UNAUTHORIZED"));
    let cookie = common::sign_in(&a);
    let r = a.req(
        "GET",
        "/api/machines/m1/api/hub",
        &[("Cookie", &cookie)],
        None,
    );
    assert_eq!(r.status, 200, "{}", r.body);
}

fn remote_answering(
    c: &TestCore,
    first: (u16, &'static str),
    then: (u16, &'static str),
) -> FakeRemote {
    fake_remote(
        c,
        Arc::new(move |seen, before| {
            if seen.path != "/api/hub" {
                return Answer::json(200, "{}");
            }
            let (status, body) = if before == 0 { first } else { then };
            Answer::json(status, body)
        }),
    )
}

const UNAUTHORIZED: (u16, &str) = (
    401,
    r#"{"error":{"code":"UNAUTHORIZED","message":"Sign in first."}}"#,
);

const NO_PASSWORD: (u16, &str) = (
    403,
    r#"{"error":{"code":"NO_PASSWORD","message":"Set a password first."}}"#,
);

const LOCKED: (u16, &str) = (
    423,
    r#"{"error":{"code":"LOCKED","message":"The Hub is locked."}}"#,
);

const HUB: (u16, &str) = (200, r#"{"api":2,"version":"x","pid":1}"#);

#[test]
fn a_new_remote_token_is_read_and_the_request_sent_again() {
    let a = common::start();
    let remote = remote_answering(&a, UNAUTHORIZED, HUB);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    a.machines()
        .set_token_for_test(&"m1".to_string(), "new-token");
    let r = a.req(
        "POST",
        "/api/machines/m1/api/hub",
        &[("Authorization", &a.bearer()), JSON],
        Some(r#"{"same":"body"}"#),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["pid"], 1);
    assert_eq!(r.header("set-cookie"), None);
    let seen = remote.seen_at("/api/hub");
    assert_eq!(seen.len(), 2, "{seen:?}");
    assert_eq!(seen[0].body, r#"{"same":"body"}"#);
    assert_eq!(seen[1].body, seen[0].body);
    assert_eq!(seen[1].header("authorization"), Some("Bearer new-token"));
    assert_eq!(
        a.machines().get(&"m1".to_string()).unwrap().state,
        MachineState::Connected
    );
}

fn goes_offline_on(answer: (u16, &'static str), with_new_token: bool) {
    let a = common::start();
    let remote = remote_answering(&a, answer, answer);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    if with_new_token {
        a.machines()
            .set_token_for_test(&"m1".to_string(), "new-token");
    }
    let r = get(&a, "/api/machines/m1/api/hub");
    assert_eq!(
        (r.status, r.code().as_str()),
        (503, "MACHINE_OFFLINE"),
        "{answer:?}"
    );
    let tries = if with_new_token { 2 } else { 1 };
    assert_eq!(remote.seen_at("/api/hub").len(), tries, "{answer:?}");
    let view = a.machines().get(&"m1".to_string()).unwrap();
    assert_eq!(
        (view.state, view.reason),
        (MachineState::Offline, Some(Reason::HubMissing))
    );
    let events = state_events(&a, |events| {
        states_of(events, "m1").last() == Some(&"offline")
    });
    let offline = events.last().unwrap();
    assert_eq!(offline["data"]["reason"], "hub_missing", "{events:?}");
}

#[test]
fn a_remote_that_keeps_refusing_takes_the_machine_offline() {
    for answer in [UNAUTHORIZED, NO_PASSWORD, LOCKED] {
        goes_offline_on(answer, true);
        goes_offline_on(answer, false);
    }
}

fn set_cache(c: &TestCore, id: &str, cache: Option<&str>) {
    c.db()
        .execute(
            "UPDATE machines SET sessions_cache = ?1 WHERE id = ?2",
            rusqlite::params![cache, id],
        )
        .unwrap();
}

const CACHE: &str = r#"{"sessions":[{"id":"01JREMOTE","title":"Cached"}],"seq":42,"run":"01JRUN"}"#;

#[test]
fn an_offline_machine_answers_its_list_from_the_cache() {
    let a = common::start();
    let b = common::start();
    connect_to(&a, "m1", &b);
    a.rt.block_on(
        a.machines()
            .disconnect(&"m1".to_string(), Reason::Disconnected),
    );
    set_cache(&a, "m1", Some(CACHE));

    let r = get(&a, "/api/machines/m1/api/sessions");
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(
        r.json(),
        json!({"sessions":[{"id":"01JREMOTE","title":"Cached"}],"seq":0,"run":"","offline":true})
    );
    let r = get(&a, "/api/machines/m1/api/agents");
    assert_eq!((r.status, r.code().as_str()), (503, "MACHINE_OFFLINE"));
    let r = get(&a, "/api/machines/m1/api/sessions/01JREMOTE");
    assert_eq!((r.status, r.code().as_str()), (503, "MACHINE_OFFLINE"));

    set_cache(&a, "m1", None);
    let r = get(&a, "/api/machines/m1/api/sessions");
    assert_eq!(
        r.json(),
        json!({"sessions":[],"seq":0,"run":"","offline":true})
    );
    set_cache(&a, "m1", Some("not json"));
    let r = get(&a, "/api/machines/m1/api/sessions");
    assert_eq!(
        r.json(),
        json!({"sessions":[],"seq":0,"run":"","offline":true})
    );
}

#[test]
fn an_incompatible_machine_answers_its_list_from_the_cache() {
    let a = common::start();
    connect_route(&a, "m1", Route::Incompatible);
    set_cache(&a, "m1", Some(CACHE));
    let r = get(&a, "/api/machines/m1/api/sessions");
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(
        r.json(),
        json!({"sessions":[{"id":"01JREMOTE","title":"Cached"}],"seq":0,"run":"","incompatible":true})
    );
    let r = post(&a, "/api/machines/m1/api/sessions", "{}");
    assert_eq!((r.status, r.code().as_str()), (409, "MACHINE_INCOMPATIBLE"));
}
