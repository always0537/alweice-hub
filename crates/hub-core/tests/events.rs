#![cfg(feature = "test-hooks")]

mod common;

use std::time::{Duration, Instant};

use common::live::*;
use common::{Socket, TestCore, next, origin, read_message, sign_in, try_connect};
use serde_json::Value;
use tokio_tungstenite::tungstenite::Message;

fn connect(c: &TestCore, query: &str) -> Socket {
    try_connect(c, query, &[("Authorization", &c.bearer())]).unwrap_or_else(|e| panic!("{e:?}"))
}

fn close_code(socket: &mut Socket) -> u16 {
    loop {
        match read_message(socket) {
            Ok(Message::Close(frame)) => return frame.map_or(0, |f| f.code.into()),
            Ok(_) => {}
            Err(e) => panic!("no close frame: {e}"),
        }
    }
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

fn quick_core() -> TestCore {
    core_with(|c| c.events_ping = Some(Duration::from_millis(200)))
}

fn connect_with_cookie(c: &TestCore, cookie: &str) -> Socket {
    let origin = origin(c);
    let mut socket = try_connect(c, "since=0", &[("Cookie", cookie), ("Origin", &origin)])
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(next(&mut socket)["type"], "hello");
    socket
}

fn ping_within(socket: &mut Socket, within: Duration) {
    let deadline = Instant::now() + within;
    loop {
        assert!(Instant::now() < deadline, "no ping");
        match read_message(socket).unwrap() {
            Message::Ping(_) => return,
            Message::Close(frame) => panic!("closed: {frame:?}"),
            _ => {}
        }
    }
}

fn sign_ins(c: &TestCore) -> Vec<(i64, i64)> {
    let db = c.db();
    let mut stmt = db
        .prepare("SELECT expires_at, extended_at FROM login_sessions ORDER BY expires_at")
        .unwrap();
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

#[test]
fn rechecks_do_not_extend_the_sign_in() {
    let c = quick_core();
    let cookie = sign_in(&c);
    let before = sign_ins(&c);
    assert_eq!(before.len(), 1);
    let mut socket = connect_with_cookie(&c, &cookie);
    c.clock.advance(hub_core::auth::EXTEND_EVERY_SECS * 3);
    for _ in 0..3 {
        ping_within(&mut socket, Duration::from_secs(1));
    }
    assert_eq!(sign_ins(&c), before);

    c.clock.advance(hub_core::auth::SESSION_SECS);
    assert_eq!(close_code(&mut socket), 4401);
    assert_eq!(sign_ins(&c), before);
}
