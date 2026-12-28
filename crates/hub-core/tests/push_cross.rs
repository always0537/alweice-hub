//! The notifier (PRD-25) over real HTTP, pushing needs you, done and failed of the sessions (I6,
//! I9). The push services are fakes on 127.0.0.1 (test builds take `http://` there); the browsers
//! are `hub_core::push_testing::TestBrowser`, which decrypts what the core sends. "Nothing was sent"
//! is shown with a separator: after what must send nothing, something that sends, and that is the
//! next request the service gets.

#![cfg(feature = "test-hooks")]

mod common;

use std::time::Duration;

use common::live::{self, PASSWORD, add_agent, ev, list, request, wait_until};
use common::push::*;
use common::{TestCore, sign_in};
use serde_json::json;
use sha2::{Digest, Sha256};

/// The `id_hash` of the cookie `name=value`.
fn id_hash(cookie: &str) -> String {
    let value = cookie.split_once('=').unwrap().1;
    Sha256::digest(value.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The rows of `push_subscriptions`: (endpoint, id_hash, gone).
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
fn needs_you_is_pushed() {
    let c = live::core();
    let service = PushService::start();
    let (cookie, browser) = turned_on(&c, &service, "a");
    let agent = add_agent(&c, None, "Work");
    let id = page_session(&c, &cookie, &agent, json!([request("r1")]));
    let got = service.next();
    assert_eq!(
        kind_and_session(&got, &browser),
        ("needs_you".to_string(), id.clone())
    );
    assert_eq!(got.header("Topic"), Some(topic(&id).as_str()));
}

#[test]
fn failed_is_pushed() {
    let c = live::core();
    let service = PushService::start();
    let (cookie, browser) = turned_on(&c, &service, "a");
    let agent = add_agent(&c, None, "Work");
    let error = ev("turn_ended", json!({"reason": "error", "message": "boom"}));
    let id = page_session(&c, &cookie, &agent, json!([error]));
    let got = service.next();
    assert_eq!(kind_and_session(&got, &browser), ("failed".to_string(), id));
}

#[test]
fn every_device_gets_one() {
    let c = live::core();
    let service = PushService::start();
    let (cookie, a) = turned_on(&c, &service, "a");
    let (_, b) = turned_on(&c, &service, "b");
    let agent = add_agent(&c, None, "Work");
    let id = page_done_session(&c, &cookie, &agent);
    let mut got = [service.next(), service.next()];
    got.sort_by(|x, y| x.name.cmp(&y.name));
    assert_eq!(got[0].name, "a");
    assert_eq!(got[1].name, "b");
    let done = ("done".to_string(), id.clone());
    assert_eq!(kind_and_session(&got[0], &a), done);
    assert_eq!(kind_and_session(&got[1], &b), done);

    // One each: the next event's two are the next two requests.
    let next = page_done_session(&c, &cookie, &agent);
    for _ in 0..2 {
        let got = service.next();
        let browser = if got.name == "a" { &a } else { &b };
        assert_eq!(kind_and_session(&got, browser).1, next);
    }
}

#[test]
fn a_slow_service_does_not_hold_others() {
    let c = live::core();
    let service = PushService::start();
    let delay = Duration::from_secs(3);
    service.answer("a", 201, delay);
    // `a` comes first in the list of subscriptions (they are in endpoint order).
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
    // `a`'s answer went out `delay` after its request at the soonest; `b` got its own before.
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
        // Only `b`: the next request is its, each time.
        let got = service.next();
        assert_eq!(got.name, "b");
        assert_eq!(kind_and_session(&got, &b).1, id);
    }
    assert_eq!(
        rows(&c),
        [(service.endpoint("b"), id_hash(&b_cookie), false)]
    );
}

#[test]
fn setting_the_password_cuts_everyone_off() {
    let c = live::core();
    let service = PushService::start();
    turned_on(&c, &service, "a");
    turned_on(&c, &service, "b");
    // Every sign-in ends, as `alweice-hub password set` does it, straight in the database.
    c.set_password(PASSWORD);
    let (cookie, browser) = turned_on(&c, &service, "c");
    let agent = add_agent(&c, None, "Work");
    for _ in 0..2 {
        let id = page_done_session(&c, &cookie, &agent);
        let got = service.next();
        assert_eq!(got.name, "c");
        assert_eq!(kind_and_session(&got, &browser).1, id);
    }
    let left: Vec<String> = rows(&c)
        .into_iter()
        .map(|(endpoint, _, _)| endpoint)
        .collect();
    assert_eq!(left, [service.endpoint("c")]);
}

#[test]
fn a_restart_does_not_push_again() {
    let mut c = live::core();
    let service = PushService::start();
    let (cookie, browser) = turned_on(&c, &service, "a");
    let agent = add_agent(&c, None, "Work");
    let before = page_done_session(&c, &cookie, &agent);
    assert_eq!(kind_and_session(&service.next(), &browser).1, before);

    // Stopped as the Hub stops, then started again: the subscription is still saved (the
    // device is locked now, which does not stop its notifications).
    c.shutdown_sessions();
    c.restart();
    let cookie = sign_in(&c);
    let after = page_done_session(&c, &cookie, &agent);
    let got = service.next();
    assert_eq!(
        kind_and_session(&got, &browser),
        ("done".to_string(), after)
    );
    assert!(service.got.try_recv().is_err());
}

#[test]
fn nothing_to_push_to() {
    let c = live::core();
    let service = PushService::start();
    let cookie = sign_in(&c);
    let agent = add_agent(&c, None, "Work");
    let quiet = page_done_session(&c, &cookie, &agent);
    wait_until("the first session done", || {
        list(&c)
            .iter()
            .any(|s| s["id"] == quiet && s["attention"] == "done")
    });
    // The notifier takes the notices in order: once a later one is pushed, it is past this.
    let (_, browser) = turned_on(&c, &service, "a");
    let id = page_done_session(&c, &cookie, &agent);
    let got = service.next();
    assert_eq!(kind_and_session(&got, &browser).1, id);
    let log =
        std::fs::read_to_string(c.data_dir().join("logs").join("core.log")).unwrap_or_default();
    assert!(!log.contains("ERROR"), "{log}");
}
