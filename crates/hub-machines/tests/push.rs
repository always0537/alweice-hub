#![cfg(feature = "testing")]

mod common;

use common::live::PASSWORD;
use common::push::*;
use common::{TestCore, sign_in};
use hub_machines::push::testing::TestBrowser;
use serde_json::json;
use sha2::{Digest, Sha256};

fn core() -> TestCore {
    let c = common::start();
    c.set_password(PASSWORD);
    c
}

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
fn a_test_notification_on_turning_on() {
    let c = core();
    let service = PushService::start();
    let cookie = sign_in(&c);
    let browser = TestBrowser::new();
    let endpoint = service.endpoint("a");
    let r = subscribe(&c, &cookie, &sub_body(&endpoint, &browser, Some(true)));
    assert_eq!(r.status, 204, "{}", r.body);
    let got = service.got.try_recv().expect("the test notification");
    assert_eq!(got.name, "a");
    assert_eq!(
        got.payload(&browser),
        json!({"v": 1, "kind": "test", "session": null, "title": ""})
    );
    assert_eq!(got.header("Topic"), None);
    assert_eq!(got.header("TTL"), Some("86400"));
    assert_eq!(got.header("Urgency"), Some("high"));
    assert!(service.got.try_recv().is_err());
    assert_eq!(rows(&c), [(endpoint, id_hash(&cookie), false)]);
}
