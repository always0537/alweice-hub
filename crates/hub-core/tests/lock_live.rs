//! The idle lock with test hooks (PRD-27): a shorter lock time, the event socket of a device
//! that locks, and a turn that runs on while the browser is locked.

#![cfg(feature = "test-hooks")]

mod common;

use common::live::*;
use common::{JSON, Resp, TestCore, sign_in};
use serde_json::json;

fn with_cookie(c: &TestCore, method: &str, path: &str, cookie: &str) -> Resp {
    let headers: Vec<(&str, &str)> = if method == "GET" {
        vec![("Cookie", cookie)]
    } else {
        vec![("Cookie", cookie), JSON]
    };
    c.req(method, path, &headers, (method != "GET").then_some("{}"))
}

#[test]
fn lock_after_can_be_shortened_for_tests() {
    let c = core_with(|c| c.lock_idle_secs = Some(6));
    let cookie = sign_in(&c);
    let r = with_cookie(&c, "GET", "/api/auth/state", &cookie);
    assert_eq!(r.json()["lockAfterSecs"], 6);
    c.clock.advance(5);
    assert_eq!(with_cookie(&c, "GET", "/api/sessions", &cookie).status, 200);
    c.clock.advance(1);
    let r = with_cookie(&c, "GET", "/api/sessions", &cookie);
    assert_eq!(r.status, 423, "{}", r.body);
    assert_eq!(r.code(), "LOCKED");
}

#[test]
fn a_turn_runs_on_while_locked() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    write_script(
        &c,
        live(
            json!({}),
            on_prompt(json!([
                delay(1000),
                ev("text", json!({"messageId": "m1", "delta": "done"})),
                turn_done()
            ])),
        ),
    );
    let cookie = sign_in(&c);
    let mut socket = common::try_connect(&c, "since=0", &[("Authorization", &c.bearer())])
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(common::next(&mut socket)["type"], "hello");
    create(&c, &agent, "hi");
    let r = with_cookie(&c, "POST", "/api/lock", &cookie);
    assert_eq!(r.status, 204, "{}", r.body);
    assert_eq!(with_cookie(&c, "GET", "/api/sessions", &cookie).status, 423);
    loop {
        if common::next(&mut socket)["type"] == "session.turn_ended" {
            break;
        }
    }
}
