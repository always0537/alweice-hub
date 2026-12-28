//! The session list of a remote machine, kept for when it is offline: it follows the sessions of the
//! remote, another core in this process (`connect_to`).

#![cfg(feature = "test-hooks")]

mod common;

use std::time::{Duration, Instant};

use common::TestCore;
use common::machines::{connect_to, eventually};
use serde_json::{Value, json};

fn cache_of(c: &TestCore, id: &str) -> Option<String> {
    c.db()
        .query_row(
            "SELECT sessions_cache FROM machines WHERE id = ?1",
            [id],
            |r| r.get(0),
        )
        .unwrap()
}

fn sessions_of(c: &TestCore) -> Value {
    c.req(
        "GET",
        "/api/sessions",
        &[("Authorization", &c.bearer())],
        None,
    )
    .json()
}

#[test]
fn the_session_list_is_kept_and_follows_the_remotes_changes() {
    let a = TestCore::start(&[]);
    let b = TestCore::start(&[]);
    connect_to(&a, "m1", &b);
    let cached = || cache_of(&a, "m1").map(|c| serde_json::from_str::<Value>(&c).unwrap());
    eventually(
        Duration::from_secs(5),
        "the list read on connecting",
        || cached() == Some(sessions_of(&b)),
    );

    // A change on B: the list is read again (its `seq` is B's newest).
    let start = Instant::now();
    b.sessions()
        .publish("session.added", Some("S1"), json!({"id": "S1"}));
    eventually(
        Duration::from_secs(5),
        "the list after session.added",
        || cached() == Some(sessions_of(&b)),
    );
    // Read at once when the last read is more than two seconds old, else within two seconds.
    assert!(
        start.elapsed() < Duration::from_secs(3),
        "{:?}",
        start.elapsed()
    );
    assert_eq!(cached().unwrap()["seq"], b.sessions().seq());
}
