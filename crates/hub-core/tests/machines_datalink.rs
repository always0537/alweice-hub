//! The data link of each remote machine (PRD-39, ADR-39-1): a second ssh forward, opened and
//! closed with the connection, which the file transfers go through. The container tests need
//! `HUB_TEST_SSHD_IMAGE` and a Linux `alweice-hub` for the container (`Sshd::linux_exe`), so
//! they run on Linux only; the client's requests are also tried against a fake remote, which
//! runs everywhere.

#![cfg(feature = "test-hooks")]

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::TestCore;
use common::machines::{CONNECT_WITHIN, connect_route, eventually, listens, rig, route_to};
use common::remote::{Answer, FakeRemote, fake_remote};
use hub_core::machines::{MachineState, Reason};
use serde_json::json;

/// How many `cat` `keyuser` runs: each forward's remote command waits in one.
fn remote_cats(r: &common::machines::Rig) -> usize {
    r.sh("pgrep -u keyuser -x cat | wc -l")
        .trim()
        .parse()
        .unwrap()
}

/// Waits until both forwards' remote commands run. ssh listens on the local end before the
/// remote command has started, and the data link is the last step before the machine is
/// connected, so its `cat` may come a moment after.
fn until_two_cats(r: &common::machines::Rig) {
    eventually(Duration::from_secs(10), "two remote cats", || {
        remote_cats(r) == 2
    });
}

#[test]
fn the_data_link_opens_and_closes_with_the_connection() {
    let Some(mut r) = rig(true) else {
        return;
    };
    r.add_container("m");
    r.c.restart();
    r.wait_state("m", MachineState::Connected, CONNECT_WITHIN);
    until_two_cats(&r);

    r.disconnect("m", Reason::Disconnected);
    eventually(Duration::from_secs(10), "no remote cat", || {
        remote_cats(&r) == 0
    });

    r.connect("m");
    assert_eq!(r.view("m").state, MachineState::Connected);
    until_two_cats(&r);
    r.c.machines().remove(&"m".to_string());
    eventually(Duration::from_secs(10), "no remote cat", || {
        remote_cats(&r) == 0
    });
}

#[test]
fn the_client_goes_through_the_data_link_with_the_machines_token() {
    let Some(mut r) = rig(true) else {
        return;
    };
    r.add_container("m");
    r.c.restart();
    r.wait_state("m", MachineState::Connected, CONNECT_WITHIN);
    let (status, body, port) =
        r.c.data_request("m", "GET", "/api/files/list?path=~", None)
            .unwrap();
    // The remote's files are a browser's only: 200 says the token and the mark went out.
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
    assert_ne!(port, r.local_port("m"));
    assert!(listens(port));
    r.disconnect("m", Reason::Disconnected);
    eventually(
        Duration::from_secs(10),
        "the data link's port closed",
        || !listens(port),
    );
}

// ---- the client's requests, to a fake remote ----

const HASH: &str = "/api/files/transfer/hash";
const WRITE: &str = "/api/files/transfer/write";

/// A fake remote whose transfer routes answer `first` to their first request and 200 after;
/// every other route (the relay's events) answers 200, so nothing else reads the token again.
fn answering(c: &TestCore, first: u16) -> FakeRemote {
    fake_remote(
        c,
        Arc::new(move |seen, before| {
            let transfer = seen.path == HASH || seen.path == WRITE;
            if transfer && before == 0 && first != 200 {
                Answer::json(first, r#"{"error":{"code":"UNAUTHORIZED","message":"no"}}"#)
            } else {
                Answer::json(200, r#"{"hash":"abc"}"#)
            }
        }),
    )
}

#[test]
fn the_client_sends_the_machines_token_and_nothing_of_this_core() {
    let a = TestCore::start(&[]);
    let remote = answering(&a, 200);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    let (status, body, port) = a
        .data_request("m1", "POST", HASH, Some(json!({"path": "~/a.txt"})))
        .unwrap();
    assert_eq!((status, body.as_slice()), (200, &br#"{"hash":"abc"}"#[..]));
    assert_eq!(port, remote.port);
    let seen = remote.seen_at(HASH);
    assert_eq!(seen.len(), 1, "{seen:?}");
    let seen = &seen[0];
    assert_eq!(seen.method, "POST");
    assert_eq!(
        seen.header("authorization"),
        Some(format!("Bearer {}", remote.token).as_str())
    );
    assert_eq!(seen.header("x-alweice-via"), Some("browser"));
    assert_eq!(
        seen.header("host"),
        Some(format!("127.0.0.1:{}", remote.port).as_str())
    );
    assert_eq!(seen.header("content-type"), Some("application/json"));
    assert_eq!(seen.header("cookie"), None);
    assert_eq!(seen.header("origin"), None);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&seen.body).unwrap(),
        json!({"path": "~/a.txt"})
    );
}

#[test]
fn a_new_remote_token_is_read_and_the_request_sent_again() {
    let a = TestCore::start(&[]);
    let remote = answering(&a, 401);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    a.machines().set_token_for_test(&"m1".to_string(), "new");
    let (status, body, _) = a
        .data_request("m1", "POST", HASH, Some(json!({"path": "~/a.txt"})))
        .unwrap();
    assert_eq!((status, body.as_slice()), (200, &br#"{"hash":"abc"}"#[..]));
    let seen = remote.seen_at(HASH);
    assert_eq!(seen.len(), 2, "{seen:?}");
    assert_eq!(seen[1].header("authorization"), Some("Bearer new"));
    assert_eq!(seen[1].body, seen[0].body);
    assert_eq!(
        a.machines().get(&"m1".to_string()).unwrap().state,
        MachineState::Connected
    );
}

#[test]
fn a_token_that_cannot_be_read_again_takes_the_machine_offline() {
    let a = TestCore::start(&[]);
    let remote = answering(&a, 401);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    let err = a.data_request("m1", "GET", HASH, None).unwrap_err();
    assert_eq!(err, "Offline");
    assert_eq!(remote.seen_at(HASH).len(), 1);
    let view = a.machines().get(&"m1".to_string()).unwrap();
    assert_eq!(
        (view.state, view.reason),
        (MachineState::Offline, Some(Reason::HubMissing))
    );
}

/// 200 KiB of text: the fake remote keeps bodies as text.
fn content() -> Vec<u8> {
    (0..200 * 1024).map(|i| b'a' + (i % 26) as u8).collect()
}

#[test]
fn a_streamed_body_goes_out_whole_with_its_length() {
    let a = TestCore::start(&[]);
    let remote = answering(&a, 200);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    let (status, _, _) = a
        .data_stream("m1", "PUT", &format!("{WRITE}?path=%7E%2Fa.txt"), content())
        .unwrap();
    assert_eq!(status, 200);
    let seen = remote.seen_at(WRITE);
    assert_eq!(seen.len(), 1);
    let seen = &seen[0];
    assert_eq!(seen.method, "PUT");
    assert_eq!(seen.query.as_deref(), Some("path=%7E%2Fa.txt"));
    assert_eq!(seen.header("content-length"), Some("204800"));
    assert_eq!(seen.body.as_bytes(), content().as_slice());
    assert_eq!(seen.header("x-alweice-upload"), Some("1"));
    assert_eq!(
        seen.header("content-type"),
        Some("application/octet-stream")
    );
    assert_eq!(seen.header("x-alweice-via"), Some("browser"));
    assert_eq!(
        seen.header("authorization"),
        Some(format!("Bearer {}", remote.token).as_str())
    );
}

#[test]
fn a_streamed_body_turned_away_is_not_sent_again() {
    let a = TestCore::start(&[]);
    let remote = answering(&a, 401);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    a.machines().set_token_for_test(&"m1".to_string(), "new");
    let err = a.data_stream("m1", "PUT", WRITE, content()).unwrap_err();
    assert_eq!(err, "Retry");
    assert_eq!(remote.seen_at(WRITE).len(), 1);
    assert_eq!(
        a.machines().get(&"m1".to_string()).unwrap().state,
        MachineState::Connected
    );
}
