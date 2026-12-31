#![cfg(feature = "testing")]

mod common;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::live::{PASSWORD, assert_error};
use common::push::*;
use common::{TestCore, sign_in};
use hub_machines::push::testing::TestBrowser;
use serde_json::{Value, json};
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

const NOT_A_SUBSCRIPTION: &str = "That isn't a push subscription.";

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

#[test]
fn refuses_what_is_not_a_subscription() {
    let c = core();
    let service = PushService::start();
    let cookie = sign_in(&c);
    let browser = TestBrowser::new();
    let good = sub_body(&service.endpoint("a"), &browser, None);
    let with = |key: &str, value: Value| {
        let mut body = good.clone();
        body[key] = value;
        body.to_string()
    };
    let with_key = |key: &str, value: Value| {
        let mut body = good.clone();
        body["keys"][key] = value;
        body.to_string()
    };
    let without = |key: &str| {
        let mut body = good.clone();
        body.as_object_mut().unwrap().remove(key);
        body.to_string()
    };
    let without_key = |key: &str| {
        let mut body = good.clone();
        body["keys"].as_object_mut().unwrap().remove(key);
        body.to_string()
    };
    let bodies = [
        "not json".to_string(),
        "[]".to_string(),
        "\"a string\"".to_string(),
        without("endpoint"),
        without("keys"),
        without_key("p256dh"),
        without_key("auth"),
        with("endpoint", json!(42)),
        with("keys", json!("keys")),
        with_key("p256dh", json!(42)),
        with_key("p256dh", json!(URL_SAFE_NO_PAD.encode([4u8; 64]))),
        with_key("auth", json!("not base64url!")),
        with_key("auth", json!(URL_SAFE_NO_PAD.encode([1u8; 15]))),
        with("endpoint", json!("ftp://127.0.0.1/push/a")),
        with("endpoint", json!("not a url")),
        with("test", json!("yes")),
        with("test", json!(1)),
    ];
    for body in &bodies {
        let r = with_cookie(&c, "PUT", "/api/push/subscription", &cookie, Some(body));
        assert_error(&r, 400, "BAD_REQUEST", NOT_A_SUBSCRIPTION);
    }
    assert!(rows(&c).is_empty());

    let mut padded = good.clone();
    padded["keys"]["auth"] = json!(format!("{}==", browser.auth_b64()));
    let r = subscribe(&c, &cookie, &padded);
    assert_eq!(r.status, 204, "{}", r.body);
    assert_eq!(rows(&c).len(), 1);
}
