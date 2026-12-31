#![cfg(feature = "testing")]

mod common;

use common::{JSON, TestCore};
use serde_json::Value;

fn get(c: &TestCore) -> Value {
    let bearer = c.bearer();
    let r = c.req(
        "GET",
        "/api/hub/update",
        &[("Authorization", &bearer)],
        None,
    );
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()
}

fn started() -> TestCore {
    let c = common::start();
    assert_eq!(get(&c), Value::Null);
    c
}

fn signed_in(c: &TestCore) -> String {
    c.set_password(common::live::PASSWORD);
    common::sign_in(c)
}

#[test]
fn a_cookie_is_refused_on_both_methods() {
    let c = started();
    let cookie = signed_in(&c);
    let r = c.req(
        "POST",
        "/api/hub/update",
        &[("Cookie", &cookie), JSON],
        Some("{}"),
    );
    assert_eq!(r.status, 403);
    assert_eq!(r.code(), "TOKEN_REQUIRED");
    let r = c.req("GET", "/api/hub/update", &[("Cookie", &cookie)], None);
    assert_eq!(r.status, 403);
    assert_eq!(r.code(), "TOKEN_REQUIRED");
    assert_eq!(c.updater.prepares(), 0);
}
