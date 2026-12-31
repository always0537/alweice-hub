mod common;

use common::live::PASSWORD;
use common::{JSON, Resp, START, TestCore, sign_in};
fn core() -> TestCore {
    let c = TestCore::start(&[]);
    c.set_password(PASSWORD);
    c
}

fn with_cookie(c: &TestCore, method: &str, path: &str, cookie: &str) -> Resp {
    with_cookie_as(c, method, path, cookie, None)
}

fn with_cookie_as(
    c: &TestCore,
    method: &str,
    path: &str,
    cookie: &str,
    user_agent: Option<&str>,
) -> Resp {
    let mut headers = vec![("Cookie", cookie)];
    if method != "GET" {
        headers.push(JSON);
    }
    if let Some(ua) = user_agent {
        headers.push(("User-Agent", ua));
    }
    c.req(method, path, &headers, (method != "GET").then_some("{}"))
}

type DeviceRow = (Option<String>, Option<String>, i64, Option<i64>, i64);

fn device_row(c: &TestCore) -> DeviceRow {
    c.db()
        .query_row(
            "SELECT device_id, name, created_at, last_used_at, unlock_failures
             FROM login_sessions",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .unwrap()
}

const LOCK_AFTER: i64 = 300;

fn state(c: &TestCore, cookie: &str) -> serde_json::Value {
    let r = with_cookie(c, "GET", "/api/auth/state", cookie);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()
}

fn assert_locked(r: &Resp, what: &str) {
    assert_eq!(r.status, 423, "{what}: {}", r.body);
    assert_eq!(r.code(), "LOCKED", "{what}");
    assert_eq!(r.json()["error"]["message"], "The Hub is locked.", "{what}");
}

fn last_used_at(c: &TestCore) -> Option<i64> {
    device_row(c).3
}

#[test]
fn locked_refuses_everything_but_the_allow_list() {
    let c = core();
    let cookie = sign_in(&c);
    c.clock.advance(LOCK_AFTER);
    for (method, path) in [
        ("GET", "/api/sessions"),
        ("GET", "/api/sessions/x/items"),
        ("POST", "/api/sessions/x/prompts"),
        ("POST", "/api/sessions/x/send-now"),
        ("POST", "/api/sessions/x/requests/r"),
        ("GET", "/api/pictures/x"),
        ("GET", "/api/pictures/x/view"),
        ("GET", "/api/agents"),
        ("PATCH", "/api/agents/x"),
        ("POST", "/api/hub/stop"),
        ("GET", "/api/quotas"),
        ("POST", "/api/activity"),
        ("GET", "/api/nonexistent"),
    ] {
        assert_locked(
            &with_cookie(&c, method, path, &cookie),
            &format!("{method} {path}"),
        );
    }

    let r = with_cookie(&c, "GET", "/api/auth/state", &cookie);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["locked"], true);
    let body = serde_json::json!({ "password": "not it" }).to_string();
    let r = c.req(
        "POST",
        "/api/auth/login",
        &[("Cookie", &cookie), JSON],
        Some(&body),
    );
    assert_eq!(r.status, 401, "{}", r.body);
    assert_eq!(r.code(), "WRONG_PASSWORD");
    let r = with_cookie(&c, "POST", "/api/lock", &cookie);
    assert_eq!(r.status, 204, "{}", r.body);
    let r = with_cookie(&c, "POST", "/api/unlock", &cookie);
    assert_ne!(r.status, 423, "{}", r.body);
    for path in ["/api/unlock/passkey/options", "/api/unlock/passkey"] {
        let r = with_cookie(&c, "POST", path, &cookie);
        assert_ne!(r.status, 423, "{path}: {}", r.body);
        assert_ne!(r.status, 404, "{path}: {}", r.body);
    }
    let r = with_cookie(&c, "POST", "/api/auth/logout", &cookie);
    assert_eq!(r.status, 204, "{}", r.body);
    assert_eq!(state(&c, &cookie)["signedIn"], false);
}

fn unlock(c: &TestCore, cookie: &str, password: &str) -> Resp {
    let body = serde_json::json!({ "password": password }).to_string();
    c.req(
        "POST",
        "/api/unlock",
        &[("Cookie", cookie), JSON],
        Some(&body),
    )
}

fn failures(c: &TestCore) -> Vec<i64> {
    c.db()
        .prepare("SELECT unlock_failures FROM login_sessions")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn assert_wrong(r: &Resp, left: &str) {
    assert_eq!(r.status, 401, "{}", r.body);
    assert_eq!(r.code(), "WRONG_PASSWORD");
    assert_eq!(
        r.json()["error"]["message"],
        format!("Wrong password. {left} left."),
    );
}

#[test]
fn unlock_with_the_password() {
    let c = core();
    let cookie = sign_in(&c);
    with_cookie(&c, "POST", "/api/lock", &cookie);
    assert_wrong(&unlock(&c, &cookie, "wrong"), "4 attempts");
    c.clock.advance(1000);
    let r = unlock(&c, &cookie, PASSWORD);
    assert_eq!(r.status, 204, "{}", r.body);
    let r = with_cookie(&c, "GET", "/api/sessions", &cookie);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(failures(&c), [0]);
    assert_eq!(last_used_at(&c), Some(START + 1000));
}
