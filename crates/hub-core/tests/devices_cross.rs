mod common;

use common::live::PASSWORD;
use common::{JSON, Resp, START, TestCore, sign_in};
use serde_json::Value;
use sha2::{Digest, Sha256};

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

fn devices(c: &TestCore, cookie: &str) -> Vec<Value> {
    let r = with_cookie(c, "GET", "/api/devices", cookie);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["devices"].as_array().unwrap().clone()
}

fn device_id(c: &TestCore, cookie: &str) -> String {
    c.db()
        .query_row(
            "SELECT device_id FROM login_sessions WHERE id_hash = ?1",
            [id_hash(cookie)],
            |r| r.get(0),
        )
        .unwrap()
}

fn id_hash(cookie: &str) -> String {
    let value = cookie.split_once('=').unwrap().1;
    Sha256::digest(value.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn ids(list: &[Value]) -> Vec<&str> {
    list.iter().map(|d| d["id"].as_str().unwrap()).collect()
}

fn find<'a>(list: &'a [Value], id: &str) -> &'a Value {
    list.iter().find(|d| d["id"] == id).unwrap()
}

fn assert_error(r: &Resp, status: u16, code: &str, message: &str) {
    assert_eq!(r.status, status, "{}", r.body);
    assert_eq!(r.code(), code);
    assert_eq!(r.json()["error"]["message"], message);
}

#[test]
fn background_requests_do_not_move_last_used() {
    let c = core();
    let this = sign_in(&c);
    let b = sign_in(&c);
    let b_id = device_id(&c, &b);
    c.clock.advance(120);
    for path in ["/api/sessions", "/api/quotas", "/api/auth/state"] {
        let r = with_cookie(&c, "GET", path, &b);
        assert_ne!(r.status, 423, "{path}: {}", r.body);
        assert_ne!(r.status, 401, "{path}: {}", r.body);
    }
    assert_eq!(find(&devices(&c, &this), &b_id)["lastUsedAt"], START);
    assert_eq!(with_cookie(&c, "POST", "/api/activity", &b).status, 204);
    assert_eq!(find(&devices(&c, &this), &b_id)["lastUsedAt"], START + 120);
}

fn remove(c: &TestCore, cookie: &str, id: &str) -> Resp {
    c.req(
        "DELETE",
        &format!("/api/devices/{id}"),
        &[("Cookie", cookie), JSON],
        None,
    )
}

fn rows_of(c: &TestCore, id: &str) -> i64 {
    c.db()
        .query_row(
            "SELECT count(*) FROM login_sessions WHERE device_id = ?1",
            [id],
            |r| r.get(0),
        )
        .unwrap()
}

#[test]
fn removes_another_device() {
    let c = core();
    let this = sign_in(&c);
    let b = sign_in(&c);
    let id = device_id(&c, &b);
    c.db()
        .execute(
            "UPDATE login_sessions SET passkey_id = X'0102', passkey_key = X'0304'
             WHERE device_id = ?1",
            [&id],
        )
        .unwrap();
    let r = remove(&c, &this, &id);
    assert_eq!(r.status, 204, "{}", r.body);
    assert_eq!(r.header("set-cookie"), None, "this device stays signed in");
    assert_eq!(rows_of(&c, &id), 0);
    let r = with_cookie(&c, "GET", "/api/sessions", &b);
    assert_error(&r, 401, "UNAUTHORIZED", "Sign in first.");
    assert_eq!(with_cookie(&c, "GET", "/api/sessions", &this).status, 200);
    assert_eq!(ids(&devices(&c, &this)), vec![device_id(&c, &this)]);
}
