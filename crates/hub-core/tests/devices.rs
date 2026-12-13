//! The device list (PRD-27) over real HTTP, with a clock the tests move: listing the signed-in
//! browsers, renaming one and removing one.

mod common;

use common::live::PASSWORD;
use common::{JSON, Resp, START, TestCore, sign_in};
use hub_core::clock::Clock;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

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
    let body = json!({ "password": PASSWORD }).to_string();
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

/// `GET /api/devices` with the cookie; the list.
fn devices(c: &TestCore, cookie: &str) -> Vec<Value> {
    let r = with_cookie(c, "GET", "/api/devices", cookie);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["devices"].as_array().unwrap().clone()
}

/// The `device_id` of the sign-in with this cookie.
fn device_id(c: &TestCore, cookie: &str) -> String {
    c.db()
        .query_row(
            "SELECT device_id FROM login_sessions WHERE id_hash = ?1",
            [id_hash(cookie)],
            |r| r.get(0),
        )
        .unwrap()
}

/// The `id_hash` of the cookie `name=value`.
fn id_hash(cookie: &str) -> String {
    let value = cookie.split_once('=').unwrap().1;
    Sha256::digest(value.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A sign-in made before devices had names and use times: no name, never used. Its cookie.
fn old_sign_in(c: &TestCore, device_id: &str) -> String {
    let cookie = format!("alweice_session_{}=old-sign-in-{device_id}", c.port);
    let now = c.clock.now();
    c.db()
        .execute(
            "INSERT INTO login_sessions (id_hash, expires_at, extended_at, device_id, created_at)
             VALUES (?1, ?2, ?3, ?4, 0)",
            rusqlite::params![id_hash(&cookie), now + 86_400, now, device_id],
        )
        .unwrap();
    cookie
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

const OLD_ID: &str = "0123456789abcdef0123456789abcdef";

#[test]
fn lists_this_device() {
    let c = core();
    c.clock.advance(5);
    let cookie = sign_in_as(&c, CHROME_WINDOWS);
    let r = with_cookie(&c, "GET", "/api/devices", &cookie);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(
        r.json(),
        json!({"devices": [{
            "id": device_id(&c, &cookie),
            "name": "Chrome on Windows",
            "thisDevice": true,
            "state": "in_use",
            "lastUsedAt": START + 5,
            "passkey": false,
            "notifications": false,
        }]})
    );
}

#[test]
fn sorts_this_device_first_then_by_last_use() {
    let c = core();
    let this = sign_in(&c);
    old_sign_in(&c, OLD_ID);
    c.clock.advance(10);
    let b = sign_in(&c);
    c.clock.advance(10);
    let a = sign_in(&c);
    let list = devices(&c, &this);
    let expected = vec![
        device_id(&c, &this),
        device_id(&c, &a),
        device_id(&c, &b),
        OLD_ID.to_string(),
    ];
    assert_eq!(ids(&list), expected);
    assert_eq!(list[1]["lastUsedAt"], START + 20);
    assert_eq!(list[2]["lastUsedAt"], START + 10);
    assert_eq!(list[3]["lastUsedAt"], Value::Null);
    // The same order seen from another device starts with that one.
    let list = devices(&c, &b);
    assert_eq!(list[0]["id"], device_id(&c, &b));
    assert_eq!(list[0]["thisDevice"], true);
    assert_eq!(list[1]["id"], device_id(&c, &a));
    assert_eq!(list[1]["thisDevice"], false);
    assert_eq!(list[2]["id"], device_id(&c, &this));
}

#[test]
fn shows_in_use_and_locked() {
    let c = core();
    let this = sign_in(&c);
    let a = sign_in(&c);
    let b = sign_in(&c);
    let idle = sign_in(&c);
    assert_eq!(with_cookie(&c, "POST", "/api/lock", &a).status, 204);
    c.clock.advance(200);
    assert_eq!(with_cookie(&c, "POST", "/api/activity", &b).status, 204);
    assert_eq!(with_cookie(&c, "POST", "/api/activity", &this).status, 204);
    c.clock.advance(150);
    let list = devices(&c, &this);
    assert_eq!(find(&list, &device_id(&c, &this))["state"], "in_use");
    assert_eq!(find(&list, &device_id(&c, &a))["state"], "locked");
    assert_eq!(find(&list, &device_id(&c, &b))["state"], "in_use");
    // 350 seconds without use.
    assert_eq!(find(&list, &device_id(&c, &idle))["state"], "locked");
}

#[test]
fn an_old_sign_in_is_named_on_its_next_request() {
    let c = core();
    let this = sign_in(&c);
    let old = old_sign_in(&c, OLD_ID);
    let list = devices(&c, &this);
    let shown = find(&list, OLD_ID);
    assert_eq!(shown["name"], "Unknown device");
    assert_eq!(shown["lastUsedAt"], Value::Null);
    // The core never had its lock: locked since it started.
    assert_eq!(shown["state"], "locked");
    let name: Option<String> = c
        .db()
        .query_row(
            "SELECT name FROM login_sessions WHERE device_id = ?1",
            [OLD_ID],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(name, None, "the list does not write a name");

    // Its next request (refused: it is locked) names it.
    let r = with_cookie_as(&c, "GET", "/api/sessions", &old, Some(SAFARI_IPHONE));
    assert_eq!(r.status, 423, "{}", r.body);
    let list = devices(&c, &this);
    assert_eq!(find(&list, OLD_ID)["name"], "Safari on iPhone");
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

#[test]
fn expired_sign_ins_are_not_listed() {
    let c = core();
    let this = sign_in(&c);
    let b = sign_in(&c);
    let b_id = device_id(&c, &b);
    let now = c.clock.now();
    c.db()
        .execute(
            "UPDATE login_sessions SET expires_at = ?1 WHERE device_id = ?2",
            rusqlite::params![now, b_id],
        )
        .unwrap();
    let list = devices(&c, &this);
    assert_eq!(ids(&list), vec![device_id(&c, &this)]);
    let left: i64 = c
        .db()
        .query_row(
            "SELECT count(*) FROM login_sessions WHERE device_id = ?1",
            [&b_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(left, 0);
}

#[test]
fn shows_whether_a_passkey_is_set() {
    let c = core();
    let this = sign_in(&c);
    let other = sign_in(&c);
    c.db()
        .execute(
            "UPDATE login_sessions SET passkey_id = X'0102' WHERE id_hash = ?1",
            [id_hash(&other)],
        )
        .unwrap();
    let list = devices(&c, &this);
    assert_eq!(find(&list, &device_id(&c, &this))["passkey"], false);
    assert_eq!(find(&list, &device_id(&c, &other))["passkey"], true);
}

#[test]
fn browser_only() {
    let c = core();
    let bearer = c.bearer();
    let r = c.req("GET", "/api/devices", &[("Authorization", &bearer)], None);
    assert_error(
        &r,
        403,
        "BROWSER_ONLY",
        "This is only for a signed-in browser.",
    );
}

#[test]
fn a_locked_device_cannot_see_devices() {
    let c = core();
    let this = sign_in(&c);
    assert_eq!(with_cookie(&c, "POST", "/api/lock", &this).status, 204);
    let r = with_cookie(&c, "GET", "/api/devices", &this);
    assert_error(&r, 423, "LOCKED", "The Hub is locked.");
}

#[test]
fn only_the_new_sign_in_after_setting_the_password() {
    let c = core();
    sign_in(&c);
    sign_in(&c);
    c.set_password(PASSWORD);
    let cookie = sign_in(&c);
    let list = devices(&c, &cookie);
    assert_eq!(ids(&list), vec![device_id(&c, &cookie)]);
    assert_eq!(list[0]["thisDevice"], true);
}

/// `PATCH /api/devices/{id}` with this body.
fn rename(c: &TestCore, cookie: &str, id: &str, body: &str) -> Resp {
    c.req(
        "PATCH",
        &format!("/api/devices/{id}"),
        &[("Cookie", cookie), JSON],
        Some(body),
    )
}

fn stored_name(c: &TestCore, id: &str) -> Option<String> {
    c.db()
        .query_row(
            "SELECT name FROM login_sessions WHERE device_id = ?1",
            [id],
            |r| r.get(0),
        )
        .unwrap()
}

#[test]
fn renames_a_device() {
    let c = core();
    let this = sign_in_as(&c, CHROME_WINDOWS);
    let id = device_id(&c, &this);
    let r = rename(&c, &this, &id, r#"{"name":"  My laptop  "}"#);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(
        r.json(),
        json!({
            "id": id,
            "name": "My laptop",
            "thisDevice": true,
            "state": "in_use",
            "lastUsedAt": START,
            "passkey": false,
            "notifications": false,
        })
    );
    assert_eq!(stored_name(&c, &id).as_deref(), Some("My laptop"));
    assert_eq!(devices(&c, &this)[0]["name"], "My laptop");
}

#[test]
fn rename_checks_the_length() {
    let c = core();
    let this = sign_in(&c);
    let id = device_id(&c, &this);
    let before = stored_name(&c, &id);
    let too_long = "a".repeat(61);
    for name in ["", "   ", too_long.as_str()] {
        let body = json!({ "name": name }).to_string();
        let r = rename(&c, &this, &id, &body);
        assert_error(
            &r,
            400,
            "BAD_REQUEST",
            "A device name must be 1 to 60 characters.",
        );
    }
    assert_eq!(stored_name(&c, &id), before);
    // 60 characters, counted as characters, not bytes.
    let sixty = format!("{}{}", "筆".repeat(30), "b".repeat(30));
    let body = json!({ "name": format!(" {sixty} ") }).to_string();
    let r = rename(&c, &this, &id, &body);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["name"], sixty.as_str());
    assert_eq!(stored_name(&c, &id), Some(sixty));
}

#[test]
fn rename_body_checks() {
    let c = core();
    let this = sign_in(&c);
    let id = device_id(&c, &this);
    for body in ["[]", "\"My laptop\"", "not json"] {
        let r = rename(&c, &this, &id, body);
        assert_error(&r, 400, "BAD_REQUEST", "The body must be a JSON object.");
    }
    for body in [r#"{}"#, r#"{"name":null}"#, r#"{"name":5}"#] {
        let r = rename(&c, &this, &id, body);
        assert_error(&r, 400, "BAD_REQUEST", "\"name\" must be a string.");
    }
}

#[test]
fn renames_another_device() {
    let c = core();
    let this = sign_in(&c);
    let other = sign_in_as(&c, SAFARI_IPHONE);
    let id = device_id(&c, &other);
    let r = rename(&c, &this, &id, r#"{"name":"Phone"}"#);
    assert_eq!(r.status, 200, "{}", r.body);
    let shown = r.json();
    assert_eq!(shown["id"], id.as_str());
    assert_eq!(shown["name"], "Phone");
    assert_eq!(shown["thisDevice"], false);
    assert_eq!(stored_name(&c, &id).as_deref(), Some("Phone"));
}

#[test]
fn renaming_a_gone_device() {
    let c = core();
    let this = sign_in(&c);
    let other = sign_in(&c);
    let gone = device_id(&c, &other);
    assert_eq!(
        with_cookie(&c, "POST", "/api/auth/logout", &other).status,
        204
    );
    for id in [gone.as_str(), OLD_ID, "not-a-device-id"] {
        let r = rename(&c, &this, id, r#"{"name":"Phone"}"#);
        assert_error(&r, 404, "DEVICE_GONE", "That device is already signed out.");
    }
}

#[test]
fn renaming_is_browser_only() {
    let c = core();
    let this = sign_in(&c);
    let id = device_id(&c, &this);
    let bearer = c.bearer();
    let r = c.req(
        "PATCH",
        &format!("/api/devices/{id}"),
        &[("Authorization", &bearer), JSON],
        Some(r#"{"name":"Phone"}"#),
    );
    assert_error(
        &r,
        403,
        "BROWSER_ONLY",
        "This is only for a signed-in browser.",
    );
}

#[test]
fn a_locked_device_cannot_rename() {
    let c = core();
    let this = sign_in(&c);
    let id = device_id(&c, &this);
    assert_eq!(with_cookie(&c, "POST", "/api/lock", &this).status, 204);
    let r = rename(&c, &this, &id, r#"{"name":"Phone"}"#);
    assert_error(&r, 423, "LOCKED", "The Hub is locked.");
}

/// `DELETE /api/devices/{id}`.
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

#[cfg(feature = "test-hooks")]
#[test]
fn removing_closes_its_socket_with_4401() {
    use std::time::{Duration, Instant};
    use tokio_tungstenite::tungstenite::Message;

    let mut c = core();
    // Pings a minute apart: only the removal can wake the socket.
    c.events_ping = Some(Duration::from_secs(60));
    c.restart();
    let this = sign_in(&c);
    let b = sign_in(&c);
    let origin = common::origin(&c);
    let mut socket = common::try_connect(&c, "since=0", &[("Cookie", &b), ("Origin", &origin)])
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(common::next(&mut socket)["type"], "hello");

    let r = remove(&c, &this, &device_id(&c, &b));
    assert_eq!(r.status, 204, "{}", r.body);
    let start = Instant::now();
    let code: u16 = loop {
        match common::read_message(&mut socket) {
            Ok(Message::Close(frame)) => break frame.map_or(0, |f| f.code.into()),
            Ok(_) => {}
            Err(e) => panic!("no close frame: {e}"),
        }
    };
    assert_eq!(code, hub_core::events::SIGNED_OUT);
    assert!(
        start.elapsed() < Duration::from_secs(1),
        "{:?}",
        start.elapsed()
    );
}

#[test]
fn removing_this_device_signs_out() {
    let c = core();
    let this = sign_in(&c);
    let r = remove(&c, &this, &device_id(&c, &this));
    assert_eq!(r.status, 204, "{}", r.body);
    let cleared = r.header("set-cookie").unwrap();
    assert!(
        cleared.starts_with(&format!("alweice_session_{}=;", c.port)),
        "{cleared}"
    );
    assert!(cleared.contains("Max-Age=0"), "{cleared}");
    let r = with_cookie(&c, "GET", "/api/sessions", &this);
    assert_error(&r, 401, "UNAUTHORIZED", "Sign in first.");
}

#[test]
fn removing_twice() {
    let c = core();
    let this = sign_in(&c);
    let b = sign_in(&c);
    let id = device_id(&c, &b);
    assert_eq!(remove(&c, &this, &id).status, 204);
    let r = remove(&c, &this, &id);
    assert_error(&r, 404, "DEVICE_GONE", "That device is already signed out.");
    let r = remove(&c, &this, "not-a-device-id");
    assert_error(&r, 404, "DEVICE_GONE", "That device is already signed out.");
}

#[test]
fn removing_a_locked_device() {
    let c = core();
    let this = sign_in(&c);
    let b = sign_in(&c);
    assert_eq!(with_cookie(&c, "POST", "/api/lock", &b).status, 204);
    assert_eq!(remove(&c, &this, &device_id(&c, &b)).status, 204);
    let r = with_cookie(&c, "GET", "/api/auth/state", &b);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["signedIn"], false);
}

#[test]
fn removing_is_browser_only() {
    let c = core();
    let this = sign_in(&c);
    let id = device_id(&c, &this);
    let bearer = c.bearer();
    let r = c.req(
        "DELETE",
        &format!("/api/devices/{id}"),
        &[("Authorization", &bearer), JSON],
        None,
    );
    assert_error(
        &r,
        403,
        "BROWSER_ONLY",
        "This is only for a signed-in browser.",
    );
    assert_eq!(rows_of(&c, &id), 1);
}

#[test]
fn a_locked_device_cannot_remove() {
    let c = core();
    let this = sign_in(&c);
    let b = sign_in(&c);
    let id = device_id(&c, &b);
    assert_eq!(with_cookie(&c, "POST", "/api/lock", &this).status, 204);
    let r = remove(&c, &this, &id);
    assert_error(&r, 423, "LOCKED", "The Hub is locked.");
    assert_eq!(rows_of(&c, &id), 1);
}
