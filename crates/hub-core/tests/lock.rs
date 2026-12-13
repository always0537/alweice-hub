//! Devices and the idle lock (PRD-27) over real HTTP, with a clock the tests move: what a
//! sign-in records, the gate's 423, `auth/state`'s new fields, `activity`, `lock` and `unlock`.

mod common;

use common::live::PASSWORD;
use common::{JSON, Resp, START, TestCore, sign_in};

const CHROME_WINDOWS: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const SAFARI_IPHONE: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Mobile/15E148 Safari/604.1";

/// A core with the password set.
fn core() -> TestCore {
    let c = TestCore::start(&[]);
    c.set_password(PASSWORD);
    c
}

/// Signs in from a browser with this User-Agent; the `Cookie` header value.
fn sign_in_as(c: &TestCore, user_agent: &str) -> String {
    let body = serde_json::json!({ "password": PASSWORD }).to_string();
    let r = c.req(
        "POST",
        "/api/auth/login",
        &[JSON, ("User-Agent", user_agent)],
        Some(&body),
    );
    assert_eq!(r.status, 204, "{}", r.body);
    r.header("set-cookie")
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string()
}

/// A request with the cookie (and a JSON body `{}` for anything but GET).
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

/// `(device_id, name, created_at, last_used_at, unlock_failures)` of the only sign-in.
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

fn is_hex_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[test]
fn sign_in_records_the_device() {
    let c = core();
    c.clock.advance(5);
    sign_in_as(&c, CHROME_WINDOWS);
    let (id, name, created_at, last_used_at, failures) = device_row(&c);
    assert!(is_hex_id(id.as_deref().unwrap()), "{id:?}");
    assert_eq!(name.as_deref(), Some("Chrome on Windows"));
    assert_eq!(created_at, START + 5);
    assert_eq!(last_used_at, Some(START + 5));
    assert_eq!(failures, 0);

    // Without a User-Agent; each sign-in gets an id of its own.
    sign_in(&c);
    let rows: Vec<(String, String)> = c
        .db()
        .prepare("SELECT device_id, name FROM login_sessions ORDER BY name")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].1, "Browser on Unknown OS");
    assert_eq!(rows[1].1, "Chrome on Windows");
    assert_ne!(rows[0].0, rows[1].0);
}

#[test]
fn a_null_name_is_filled_on_the_next_request() {
    let c = core();
    let cookie = sign_in_as(&c, CHROME_WINDOWS);
    c.db()
        .execute("UPDATE login_sessions SET name = NULL", [])
        .unwrap();
    let r = with_cookie_as(&c, "GET", "/api/sessions", &cookie, Some(SAFARI_IPHONE));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(device_row(&c).1.as_deref(), Some("Safari on iPhone"));
    // A name already there stays.
    with_cookie_as(&c, "GET", "/api/sessions", &cookie, Some(CHROME_WINDOWS));
    assert_eq!(device_row(&c).1.as_deref(), Some("Safari on iPhone"));
}
