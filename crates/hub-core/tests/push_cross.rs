#![cfg(feature = "test-hooks")]

mod common;

use std::time::Duration;

use common::TestCore;
use common::live::{self, add_agent};
use common::push::*;
use serde_json::json;
use sha2::{Digest, Sha256};

fn id_hash(cookie: &str) -> String {
    let value = cookie.split_once('=').unwrap().1;
    Sha256::digest(value.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn rows(c: &TestCore) -> Vec<(String, String, bool)> {
    let db = c.db();
    let mut stmt = db
        .prepare("SELECT endpoint, id_hash, gone FROM push_subscriptions ORDER BY endpoint")
        .unwrap();
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

#[test]
fn a_done_conversation_is_pushed() {
    let c = live::core();
    let service = PushService::start();
    let (cookie, browser) = turned_on(&c, &service, "a");
    let agent = add_agent(&c, None, "Work");
    let id = page_done_session(&c, &cookie, &agent);
    let got = service.next();
    assert_eq!(got.name, "a");
    assert_eq!(
        got.payload(&browser),
        json!({"v": 1, "kind": "done", "session": id, "title": listed_title(&c, &id)})
    );
    let expected = topic(&id);
    assert_eq!(expected.len(), 32);
    assert_eq!(got.header("Topic"), Some(expected.as_str()));
    assert_eq!(got.header("TTL"), Some("86400"));
    assert_eq!(got.header("Urgency"), Some("high"));
    assert_eq!(got.header("Content-Encoding"), Some("aes128gcm"));
}

#[test]
fn a_slow_service_does_not_hold_others() {
    let c = live::core();
    let service = PushService::start();
    let delay = Duration::from_secs(3);
    service.answer("a", 201, delay);
    turned_on(&c, &service, "a");
    let (cookie, b) = turned_on(&c, &service, "b");
    let agent = add_agent(&c, None, "Work");
    let id = page_done_session(&c, &cookie, &agent);
    let first = service.next();
    let second = service.next();
    let (slow, quick) = if first.name == "a" {
        (first, second)
    } else {
        (second, first)
    };
    assert_eq!((slow.name.as_str(), quick.name.as_str()), ("a", "b"));
    assert_eq!(kind_and_session(&quick, &b).1, id);
    assert!(
        quick.at < slow.at + delay,
        "b came {:?} after a",
        quick.at - slow.at
    );
}

#[test]
fn a_signed_out_device_gets_nothing() {
    let c = live::core();
    let service = PushService::start();
    let (a, _) = turned_on(&c, &service, "a");
    let (b_cookie, b) = turned_on(&c, &service, "b");
    let r = with_cookie(&c, "POST", "/api/auth/logout", &a, Some("{}"));
    assert_eq!(r.status, 204, "{}", r.body);
    let agent = add_agent(&c, None, "Work");
    for _ in 0..2 {
        let id = page_done_session(&c, &b_cookie, &agent);
        let got = service.next();
        assert_eq!(got.name, "b");
        assert_eq!(kind_and_session(&got, &b).1, id);
    }
    assert_eq!(
        rows(&c),
        [(service.endpoint("b"), id_hash(&b_cookie), false)]
    );
}
