#![cfg(feature = "testing")]

mod common;

use common::TestCore;
use common::machines::{browser, connect_to, with_token};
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
fn only_the_token_may_say_now_or_cancel() {
    let c = started();
    let cookie = signed_in(&c);
    connect_to(&c, "m1", &started());
    for path in ["/api/hub/update/now", "/api/hub/update/cancel"] {
        let r = browser(&c, &cookie, "POST", path, Some("{}"));
        assert_eq!((r.status, r.code().as_str()), (403, "TOKEN_REQUIRED"));
        let r = with_token(&c, "POST", path, Some("{}"));
        assert_eq!((r.status, r.code().as_str()), (409, "NOT_WAITING"));
        let forwarded = format!("/api/machines/m1{path}");
        let r = with_token(&c, "POST", &forwarded, Some("{}"));
        assert_eq!((r.status, r.code().as_str()), (404, "NOT_FORWARDED"));
    }
}
