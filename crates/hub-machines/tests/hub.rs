//! `GET /api/hub` and `POST /api/hub/stop`.

#![cfg(feature = "testing")]

mod common;

use common::{JSON, TestCore};

/// Signs in through the API and returns the `Cookie` header value.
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
fn hub_info_with_the_token_and_with_a_cookie() {
    let c = common::start();
    let bearer = c.bearer();
    let expected = serde_json::json!({
        "api": hub_base::API_VERSION,
        "version": env!("CARGO_PKG_VERSION"),
        "pid": std::process::id(),
        "os": match hub_platform::host_os() {
            hub_platform::HostOs::Windows => "windows",
            hub_platform::HostOs::Linux => "linux",
        },
        "features": ["files", "files-manage", "files-transfer", "files-edit", "send-pictures", "plugins", "project-plugins", "plugin-updates", "plugin-settings", "plugin-auto-update", "request-replies", "service-tools"],
    });
    // No password yet: the token works, a request without anything is refused.
    let r = c.req("GET", "/api/hub", &[("Authorization", &bearer)], None);
    assert_eq!(r.status, 200);
    assert_eq!(r.json(), expected);
    let r = c.get("/api/hub");
    assert_eq!(r.status, 403);
    assert_eq!(r.code(), "NO_PASSWORD");

    let cookie = sign_in(&c, "a test password");
    let r = c.req("GET", "/api/hub", &[("Cookie", &cookie)], None);
    assert_eq!(r.status, 200);
    assert_eq!(r.json(), expected);
    let r = c.get("/api/hub");
    assert_eq!(r.status, 401);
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
    // Nothing above stopped it.
    assert_eq!(c.get("/api/auth/state").status, 200);
}

#[test]
fn stop_twice_is_202_both_times() {
    let c = common::start();
    let bearer = c.bearer();
    for _ in 0..2 {
        let r = c.req(
            "POST",
            "/api/hub/stop",
            &[("Authorization", &bearer), JSON],
            Some("{}"),
        );
        assert_eq!(r.status, 202);
    }
}
