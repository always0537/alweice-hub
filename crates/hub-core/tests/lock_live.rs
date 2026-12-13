//! The idle lock with test hooks (PRD-27): a shorter lock time, the event socket of a device
//! that locks, and a turn that runs on while the browser is locked.

#![cfg(feature = "test-hooks")]

mod common;

use common::live::*;
use std::time::{Duration, Instant};

use common::{JSON, Resp, Socket, TestCore, read_message, sign_in};
use serde_json::json;
use tokio_tungstenite::tungstenite::{self, Message};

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

/// Connects as the browser with `cookie`; its `hello` read.
fn browser(c: &TestCore, cookie: &str) -> Socket {
    let origin = common::origin(c);
    let mut socket = common::try_connect(c, "since=0", &[("Cookie", cookie), ("Origin", &origin)])
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(common::next(&mut socket)["type"], "hello");
    socket
}

/// The code of the close frame the server sends next, and how long it took to come.
fn close_code(socket: &mut Socket) -> (u16, Duration) {
    let start = Instant::now();
    loop {
        match read_message(socket) {
            Ok(Message::Close(frame)) => {
                return (frame.map_or(0, |f| f.code.into()), start.elapsed());
            }
            Ok(_) => {}
            Err(e) => panic!("no close frame: {e}"),
        }
    }
}

/// Reads for `quiet`: nothing but pings may come, and the socket stays open.
fn stays_open(socket: &mut Socket, quiet: Duration) {
    let end = Instant::now() + quiet;
    while let Some(left) = end
        .checked_duration_since(Instant::now())
        .filter(|d| !d.is_zero())
    {
        socket.get_mut().set_read_timeout(Some(left)).unwrap();
        match read_message(socket) {
            Ok(Message::Ping(_) | Message::Pong(_)) => {}
            Err(tungstenite::Error::Io(e))
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                break;
            }
            other => panic!("{other:?}"),
        }
    }
    socket
        .get_mut()
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
}

fn core_log(c: &TestCore) -> String {
    std::fs::read_to_string(c.data_dir().join("logs").join("core.log")).unwrap_or_default()
}

/// Pings a minute apart: only a lock change (or the device's time to lock) wakes a socket.
fn slow_ping_core() -> TestCore {
    core_with(|c| c.events_ping = Some(Duration::from_secs(60)))
}

#[test]
fn lock_closes_the_socket_with_4423() {
    let c = slow_ping_core();
    let one = sign_in(&c);
    let two = sign_in(&c);
    let mut first = browser(&c, &one);
    let mut second = browser(&c, &two);
    let r = with_cookie(&c, "POST", "/api/lock", &one);
    assert_eq!(r.status, 204, "{}", r.body);
    let (code, took) = close_code(&mut first);
    assert_eq!(code, hub_core::events::LOCKED);
    assert!(took < Duration::from_secs(1), "{took:?}");
    assert!(core_log(&c).contains(hub_core::events::LOCKED_LOG));

    // The other device's socket stays until it locks too.
    stays_open(&mut second, Duration::from_millis(500));
    with_cookie(&c, "POST", "/api/lock", &two);
    assert_eq!(close_code(&mut second).0, hub_core::events::LOCKED);
}

#[test]
fn idle_closes_the_socket_with_4423() {
    let c = core_with(|c| c.events_ping = Some(Duration::from_millis(200)));
    let cookie = sign_in(&c);
    let mut socket = browser(&c, &cookie);
    stays_open(&mut socket, Duration::from_millis(500));
    c.clock.advance(300);
    let (code, took) = close_code(&mut socket);
    assert_eq!(code, hub_core::events::LOCKED);
    assert!(took < Duration::from_secs(1), "{took:?}");
}

#[test]
fn a_gone_sign_in_closes_with_4401_not_4423() {
    let c = slow_ping_core();
    let cookie = sign_in(&c);
    let mut socket = browser(&c, &cookie);
    let r = with_cookie(&c, "POST", "/api/auth/logout", &cookie);
    assert_eq!(r.status, 204, "{}", r.body);
    let (code, took) = close_code(&mut socket);
    assert_eq!(code, hub_core::events::SIGNED_OUT);
    assert!(took < Duration::from_secs(1), "{took:?}");
}

#[test]
fn the_time_to_lock_wakes_the_socket() {
    // Pings a minute apart: only the socket's own wait for its device's time to lock can close
    // it. That wait is in real seconds (2 here); the clock is moved past it meanwhile.
    let c = core_with(|c| {
        c.events_ping = Some(Duration::from_secs(60));
        c.lock_idle_secs = Some(2);
    });
    let cookie = sign_in(&c);
    let mut socket = browser(&c, &cookie);
    c.clock.advance(2);
    let (code, took) = close_code(&mut socket);
    assert_eq!(code, hub_core::events::LOCKED);
    assert!(took < Duration::from_secs(10), "{took:?}");
}
