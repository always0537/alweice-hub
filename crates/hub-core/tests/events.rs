#![cfg(feature = "test-hooks")]

mod common;

use common::live::*;
use common::{Socket, TestCore, next, origin, sign_in, try_connect};
use serde_json::Value;

fn connect(c: &TestCore, query: &str) -> Socket {
    try_connect(c, query, &[("Authorization", &c.bearer())]).unwrap_or_else(|e| panic!("{e:?}"))
}

#[test]
fn events_need_sign_in_and_same_origin() {
    let c = core();
    let (status, body) = try_connect(&c, "since=0", &[]).unwrap_err();
    assert_eq!(status, 401, "{body}");
    assert!(body.contains("UNAUTHORIZED"), "{body}");

    let auth = c.bearer();
    let (status, body) = try_connect(
        &c,
        "since=0",
        &[("Authorization", &auth), ("Host", "evil.example")],
    )
    .unwrap_err();
    assert_eq!(status, 421, "{body}");
    assert!(body.contains("BAD_HOST"), "{body}");

    let cookie = sign_in(&c);
    let (status, body) = try_connect(
        &c,
        "since=0",
        &[("Cookie", &cookie), ("Origin", "http://evil.example")],
    )
    .unwrap_err();
    assert_eq!(status, 403, "{body}");
    let error: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(error["error"]["code"], "CROSS_SITE", "{body}");

    let origin = origin(&c);
    let mut socket = try_connect(&c, "since=0", &[("Cookie", &cookie), ("Origin", &origin)])
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(next(&mut socket)["type"], "hello");
    let mut socket = connect(&c, "since=0");
    assert_eq!(next(&mut socket)["type"], "hello");
}
