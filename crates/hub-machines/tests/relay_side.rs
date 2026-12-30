#![cfg(feature = "testing")]

mod common;

use std::time::Duration;

use common::live::{self, wait_until};
use common::quota::{browser, close};
use common::{Socket, TestCore, next, origin, sign_in, try_connect};
use tokio_tungstenite::tungstenite::Message;

fn relay(c: &TestCore) -> Socket {
    let mut socket = try_connect(c, "since=0&relay=1", &[("Authorization", &c.bearer())])
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(next(&mut socket)["type"], "hello");
    socket
}

fn wait_count(what: &str, n: usize, count: impl Fn() -> usize) {
    wait_until(&format!("{what} to be {n}"), || count() == n);
}

#[test]
fn a_relay_counts_while_it_is_open() {
    let c = live::core();
    let socket = relay(&c);
    assert_eq!(c.relays(), 1);
    assert_eq!(c.browsers(), 0);
    let second = relay(&c);
    assert_eq!(c.relays(), 2);
    close(socket);
    wait_count("relays", 1, || c.relays());
    close(second);
    wait_count("relays", 0, || c.relays());

    let cookie = sign_in(&c);
    let origin = origin(&c);
    let headers = [("Cookie", cookie.as_str()), ("Origin", origin.as_str())];
    let _browser = try_connect(&c, "since=0&relay=1", &headers).unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(c.browsers(), 1);
    assert_eq!(c.relays(), 0);

    let bearer = c.bearer();
    let mut open = Vec::new();
    for query in [
        "since=0",
        "since=0&relay=0",
        "since=0&relay=true",
        "since=0&relay=",
    ] {
        let socket = try_connect(&c, query, &[("Authorization", &bearer)])
            .unwrap_or_else(|e| panic!("{query}: {e:?}"));
        assert_eq!(c.relays(), 0, "{query}");
        open.push(socket);
    }
    assert_eq!(c.browsers(), 1);
}

fn logged(c: &TestCore, text: &str) -> bool {
    std::fs::read_to_string(c.data_dir().join("logs").join("core.log"))
        .unwrap_or_default()
        .lines()
        .any(|l| l.ends_with(text))
}

fn pinging_core() -> TestCore {
    live::core_with(|c| {
        c.base_hooks_mut().events_ping = Some(Duration::from_millis(100));
        c.hooks_mut().relay_pong_timeout = Some(Duration::from_millis(500));
    })
}

#[test]
fn a_relay_answering_no_ping_is_closed() {
    let c = pinging_core();
    let mut socket = relay(&c);
    wait_until("the pong timeout", || {
        logged(&c, hub_machines::events::RELAY_PONG_TIMEOUT_LOG)
    });
    loop {
        match common::read_message(&mut socket) {
            Ok(Message::Close(frame)) => {
                assert_eq!(frame.map(|f| u16::from(f.code)), Some(1001));
                break;
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    wait_count("relays", 0, || c.relays());
}

#[test]
fn a_relay_answering_pings_stays() {
    let c = pinging_core();
    let mut socket = relay(&c);
    // tungstenite answers a ping only as it reads.
    let start = std::time::Instant::now();
    while start.elapsed() < Duration::from_secs(2) {
        if let Message::Close(frame) = common::read_message(&mut socket).unwrap() {
            panic!("closed: {frame:?}");
        }
    }
    assert_eq!(c.relays(), 1);
    assert!(!logged(&c, hub_machines::events::RELAY_PONG_TIMEOUT_LOG));
}

#[test]
fn a_browser_is_not_checked_for_pongs() {
    let c = pinging_core();
    let _socket = browser(&c);
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(c.browsers(), 1);
    assert!(!logged(&c, hub_machines::events::RELAY_PONG_TIMEOUT_LOG));
}
