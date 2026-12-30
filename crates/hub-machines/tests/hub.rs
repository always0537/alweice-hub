#![cfg(feature = "testing")]

mod common;

use common::{JSON, TestCore};
use hub_base::stop::{StopReason, StopRequest};

fn sign_in(c: &TestCore, password: &str) -> String {
    c.set_password(password);
    let r = c.req(
        "POST",
        "/api/auth/login",
        &[JSON],
        Some(&format!(r#"{{"password":"{password}"}}"#)),
    );
    assert_eq!(r.status, 204, "{}", r.body);
    let set = r.header("set-cookie").unwrap();
    set.split(';').next().unwrap().to_string()
}

#[test]
fn stop_with_a_cookie_is_refused_and_the_core_keeps_running() {
    let c = common::start();
    let cookie = sign_in(&c, "a test password");
    let r = c.req(
        "POST",
        "/api/hub/stop",
        &[("Cookie", &cookie), JSON],
        Some("{}"),
    );
    assert_eq!(r.status, 403);
    assert_eq!(r.code(), "TOKEN_REQUIRED");
    assert_eq!(
        r.json()["error"]["message"],
        "This action is only available from the command line."
    );
    assert_eq!(c.get("/api/auth/state").status, 200);
    assert_eq!(c.stop_requested(), None);
}

#[test]
fn a_stop_may_say_why() {
    let cases = [
        (r#"{"reason":"update"}"#, Some(StopReason::Update)),
        (r#"{"reason":"restart"}"#, Some(StopReason::Restart)),
        ("{}", None),
        (r#"{"reason":"x"}"#, None),
        ("not JSON", None),
    ];
    for (body, reason) in cases {
        let c = common::start();
        let bearer = c.bearer();
        let cookie = sign_in(&c, "a test password");
        let r = c.req(
            "POST",
            "/api/hub/stop",
            &[("Cookie", &cookie), JSON],
            Some(body),
        );
        assert_eq!((r.status, r.code().as_str()), (403, "TOKEN_REQUIRED"));
        assert_eq!(c.stop_requested(), None, "{body}");

        let stop = |body| {
            let headers = [("Authorization", &*bearer), JSON];
            c.req("POST", "/api/hub/stop", &headers, Some(body)).status
        };
        assert_eq!(stop(body), 202, "{body}");
        assert_eq!(c.stop_requested(), Some(StopRequest { reason }), "{body}");
        assert_eq!(stop("{}"), 202);
        assert_eq!(c.stop_requested(), Some(StopRequest { reason }), "{body}");
    }
}

#[test]
fn stop_with_the_token_and_a_cookie_counts_as_the_token() {
    let c = common::start();
    let cookie = sign_in(&c, "a test password");
    let bearer = c.bearer();
    let r = c.req(
        "POST",
        "/api/hub/stop",
        &[("Cookie", &cookie), ("Authorization", &bearer), JSON],
        Some("{}"),
    );
    assert_eq!(r.status, 202);
}

#[test]
fn stop_keeps_the_request_checks() {
    let c = common::start();
    let bearer = c.bearer();
    let r = c.req(
        "POST",
        "/api/hub/stop",
        &[
            ("Authorization", &bearer),
            ("Origin", "http://evil.example"),
            JSON,
        ],
        Some("{}"),
    );
    assert_eq!(r.status, 403);
    assert_eq!(r.code(), "CROSS_SITE");
    let r = c.req(
        "POST",
        "/api/hub/stop",
        &[("Authorization", &bearer), ("Content-Type", "text/plain")],
        Some("{}"),
    );
    assert_eq!(r.status, 415);
    let host = format!("evil.example:{}", c.port);
    let r = c.req(
        "POST",
        "/api/hub/stop",
        &[("Authorization", &bearer), ("Host", &host), JSON],
        Some("{}"),
    );
    assert_eq!(r.status, 421);
    assert_eq!(c.get("/api/auth/state").status, 200);
}
