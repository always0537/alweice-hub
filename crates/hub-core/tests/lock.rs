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

const LOCK_AFTER: i64 = 300;

/// The cookie after `restart()`: the same value under the new port's name.
fn renamed(c: &TestCore, cookie: &str) -> String {
    let value = cookie.split_once('=').unwrap().1;
    format!("alweice_session_{}={value}", c.port)
}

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
fn a_null_name_is_filled_even_when_locked() {
    let mut c = core();
    let cookie = sign_in_as(&c, CHROME_WINDOWS);
    c.db()
        .execute("UPDATE login_sessions SET name = NULL", [])
        .unwrap();
    c.restart();
    let cookie = renamed(&c, &cookie);
    let r = with_cookie_as(&c, "GET", "/api/sessions", &cookie, Some(SAFARI_IPHONE));
    assert_locked(&r, "after a restart");
    assert_eq!(device_row(&c).1.as_deref(), Some("Safari on iPhone"));
}

#[test]
fn state_fills_a_null_name() {
    let c = core();
    let cookie = sign_in_as(&c, CHROME_WINDOWS);
    c.db()
        .execute("UPDATE login_sessions SET name = NULL", [])
        .unwrap();
    let r = with_cookie_as(&c, "GET", "/api/auth/state", &cookie, Some(SAFARI_IPHONE));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["device"]["name"], "Safari on iPhone");
    assert_eq!(device_row(&c).1.as_deref(), Some("Safari on iPhone"));
}

#[test]
fn idle_locks_at_lock_after_secs() {
    let c = core();
    let cookie = sign_in(&c);
    c.clock.advance(LOCK_AFTER - 1);
    let r = with_cookie(&c, "GET", "/api/sessions", &cookie);
    assert_eq!(r.status, 200, "{}", r.body);
    c.clock.advance(1);
    assert_locked(
        &with_cookie(&c, "GET", "/api/sessions", &cookie),
        "at 300 s",
    );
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
    // A wrong password: the sign-in page answers, the device stays signed in.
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
    // The passkey unlock (PRD27-S2) answers for itself: this device has no passkey.
    for path in ["/api/unlock/passkey/options", "/api/unlock/passkey"] {
        let r = with_cookie(&c, "POST", path, &cookie);
        assert_ne!(r.status, 423, "{path}: {}", r.body);
        assert_ne!(r.status, 404, "{path}: {}", r.body);
    }
    let r = with_cookie(&c, "POST", "/api/auth/logout", &cookie);
    assert_eq!(r.status, 204, "{}", r.body);
    assert_eq!(state(&c, &cookie)["signedIn"], false);
}

#[test]
fn the_token_is_never_locked() {
    let c = core();
    let cookie = sign_in(&c);
    with_cookie(&c, "POST", "/api/lock", &cookie);
    assert_locked(&with_cookie(&c, "GET", "/api/sessions", &cookie), "cookie");
    let bearer = c.bearer();
    for path in ["/api/sessions", "/api/agents"] {
        let r = c.req("GET", path, &[("Authorization", &bearer)], None);
        assert_eq!(r.status, 200, "{path}: {}", r.body);
    }
}

#[test]
fn mcp_is_never_locked() {
    let c = core();
    let cookie = sign_in(&c);
    with_cookie(&c, "POST", "/api/lock", &cookie);
    let ticket = c.agent_mcp().prepare_launch("S1", &c.data_dir(), None);
    let auth = format!("Bearer {}", ticket.key);
    let r = c.req(
        "POST",
        "/mcp",
        &[("Authorization", &auth), JSON],
        Some(r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#),
    );
    assert_eq!(r.status, 200, "{}", r.body);
}

#[test]
fn a_restart_locks_every_sign_in() {
    let mut c = core();
    let cookie = sign_in(&c);
    assert_eq!(state(&c, &cookie)["locked"], false);
    c.restart();
    let cookie = renamed(&c, &cookie);
    let s = state(&c, &cookie);
    assert_eq!((&s["signedIn"], &s["locked"]), (&true.into(), &true.into()));
    assert_locked(
        &with_cookie(&c, "GET", "/api/sessions", &cookie),
        "after a restart",
    );
}

#[test]
fn sign_out_and_sign_in_again() {
    let c = core();
    let cookie = sign_in(&c);
    let r = with_cookie(&c, "POST", "/api/auth/logout", &cookie);
    assert_eq!(r.status, 204, "{}", r.body);
    assert_eq!(state(&c, &cookie)["signedIn"], false);
    let r = with_cookie(&c, "GET", "/api/sessions", &cookie);
    assert_eq!(r.status, 401, "{}", r.body);
    assert_eq!(r.code(), "UNAUTHORIZED");

    // The same browser signs in again while its sign-in is locked.
    let old = sign_in(&c);
    c.clock.advance(LOCK_AFTER);
    let body = serde_json::json!({ "password": PASSWORD }).to_string();
    let r = c.req(
        "POST",
        "/api/auth/login",
        &[("Cookie", &old), JSON],
        Some(&body),
    );
    assert_eq!(r.status, 204, "{}", r.body);
    let new = r
        .header("set-cookie")
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    assert_eq!(state(&c, &new)["locked"], false);
    let r = with_cookie(&c, "GET", "/api/sessions", &new);
    assert_eq!(r.status, 200, "{}", r.body);
    let r = with_cookie(&c, "GET", "/api/sessions", &old);
    assert_eq!(r.status, 401, "{}", r.body);
}

#[test]
fn state_fields() {
    let c = core();
    let r = c.get("/api/auth/state");
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(
        r.json(),
        serde_json::json!({
            "api": hub_core::API_VERSION,
            "passwordSet": true,
            "signedIn": false,
            "locked": null,
            "lockAfterSecs": 300,
            "device": null
        })
    );

    let cookie = sign_in_as(&c, CHROME_WINDOWS);
    let device_id = device_row(&c).0.unwrap();
    let s = state(&c, &cookie);
    assert_eq!(
        s,
        serde_json::json!({
            "api": hub_core::API_VERSION,
            "passwordSet": true,
            "signedIn": true,
            "locked": false,
            "lockAfterSecs": 300,
            "device": {
                "id": device_id,
                "name": "Chrome on Windows",
                "passkey": false,
                "passkeyAvailable": "use_localhost",
                "passkeySetupFree": true
            }
        })
    );
    // A passkey on the row.
    c.db()
        .execute("UPDATE login_sessions SET passkey_id = x'01'", [])
        .unwrap();
    assert_eq!(state(&c, &cookie)["device"]["passkey"], true);

    // Free to add a passkey for 60 s after signing in.
    c.clock.advance(60);
    assert_eq!(state(&c, &cookie)["device"]["passkeySetupFree"], true);
    c.clock.advance(1);
    assert_eq!(state(&c, &cookie)["device"]["passkeySetupFree"], false);

    // Through localhost.
    let host = format!("localhost:{}", c.port);
    let r = c.req(
        "GET",
        "/api/auth/state",
        &[("Host", &host), ("Cookie", &cookie)],
        None,
    );
    assert_eq!(r.json()["device"]["passkeyAvailable"], "yes");
}

#[test]
fn state_through_a_proxy() {
    let mut c = core();
    c.proxy_origins =
        vec![hub_core::config::ProxyOrigin::parse("https://mypc.example.ts.net").unwrap()];
    c.restart();
    let host = "mypc.example.ts.net";
    let origin = "https://mypc.example.ts.net";
    let body = serde_json::json!({ "password": PASSWORD }).to_string();
    let r = c.req(
        "POST",
        "/api/auth/login",
        &[("Host", host), ("Origin", origin), JSON],
        Some(&body),
    );
    assert_eq!(r.status, 204, "{}", r.body);
    let cookie = r
        .header("set-cookie")
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    let r = c.req(
        "GET",
        "/api/auth/state",
        &[("Host", host), ("Cookie", &cookie)],
        None,
    );
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["device"]["passkeyAvailable"], "yes");
}

#[test]
fn state_is_not_activity() {
    let c = core();
    let cookie = sign_in(&c);
    c.clock.advance(LOCK_AFTER - 1);
    assert_eq!(state(&c, &cookie)["locked"], false);
    c.clock.advance(1);
    assert_eq!(state(&c, &cookie)["locked"], true);
    assert_locked(
        &with_cookie(&c, "GET", "/api/sessions", &cookie),
        "at 300 s",
    );
}

#[test]
fn activity_keeps_it_unlocked() {
    let c = core();
    let cookie = sign_in(&c);
    c.clock.advance(200);
    let r = with_cookie(&c, "POST", "/api/activity", &cookie);
    assert_eq!(r.status, 204, "{}", r.body);
    // Sent again: the same.
    let r = with_cookie(&c, "POST", "/api/activity", &cookie);
    assert_eq!(r.status, 204, "{}", r.body);
    c.clock.advance(200);
    let r = with_cookie(&c, "GET", "/api/sessions", &cookie);
    assert_eq!(r.status, 200, "{}", r.body);

    // Locked: refused, and nothing is written.
    c.clock.advance(LOCK_AFTER);
    let before = last_used_at(&c);
    assert_locked(&with_cookie(&c, "POST", "/api/activity", &cookie), "locked");
    assert_eq!(last_used_at(&c), before);
    assert_locked(&with_cookie(&c, "GET", "/api/sessions", &cookie), "still");
}

#[test]
fn activity_writes_last_used_at_once_a_minute() {
    let c = core();
    let cookie = sign_in(&c);
    assert_eq!(last_used_at(&c), Some(START));
    c.clock.advance(59);
    with_cookie(&c, "POST", "/api/activity", &cookie);
    assert_eq!(last_used_at(&c), Some(START));
    c.clock.advance(1);
    with_cookie(&c, "POST", "/api/activity", &cookie);
    assert_eq!(last_used_at(&c), Some(START + 60));
    c.db()
        .execute("UPDATE login_sessions SET last_used_at = NULL", [])
        .unwrap();
    c.clock.advance(1);
    let r = with_cookie(&c, "POST", "/api/activity", &cookie);
    assert_eq!(r.status, 204, "{}", r.body);
    assert_eq!(last_used_at(&c), Some(START + 61));
}

#[test]
fn background_requests_are_not_use() {
    let c = core();
    let cookie = sign_in(&c);
    c.clock.advance(120);
    for path in ["/api/sessions", "/api/quotas", "/api/auth/state"] {
        let r = with_cookie(&c, "GET", path, &cookie);
        assert_eq!(r.status, 200, "{path}: {}", r.body);
    }
    assert_eq!(last_used_at(&c), Some(START));
}

fn assert_browser_only(r: &Resp, what: &str) {
    assert_eq!(r.status, 403, "{what}: {}", r.body);
    assert_eq!(r.code(), "BROWSER_ONLY", "{what}");
    assert_eq!(
        r.json()["error"]["message"],
        "This is only for a signed-in browser.",
        "{what}"
    );
}

#[test]
fn browser_only_endpoints() {
    let c = core();
    let bearer = c.bearer();
    for path in ["/api/activity", "/api/lock"] {
        let r = c.req(
            "POST",
            path,
            &[("Authorization", &bearer), JSON],
            Some("{}"),
        );
        assert_browser_only(&r, path);
    }
}

#[test]
fn lock_now() {
    let c = core();
    let cookie = sign_in(&c);
    let r = with_cookie(&c, "POST", "/api/lock", &cookie);
    assert_eq!(r.status, 204, "{}", r.body);
    assert_locked(&with_cookie(&c, "GET", "/api/sessions", &cookie), "locked");
    // Using it does not unlock it.
    assert_eq!(state(&c, &cookie)["locked"], true);
    let r = with_cookie(&c, "POST", "/api/lock", &cookie);
    assert_eq!(r.status, 204, "{}", r.body);
    assert_locked(&with_cookie(&c, "GET", "/api/sessions", &cookie), "again");
}

#[test]
fn a_locked_browser_cannot_open_events() {
    let c = core();
    let cookie = sign_in(&c);
    with_cookie(&c, "POST", "/api/lock", &cookie);
    let origin = common::origin(&c);
    let Err((status, body)) =
        common::try_connect(&c, "since=0", &[("Cookie", &cookie), ("Origin", &origin)])
    else {
        panic!("connected while locked");
    };
    assert_eq!(status, 423, "{body}");
    assert!(body.contains("\"LOCKED\""), "{body}");
}

#[test]
fn setting_the_password_ends_every_device() {
    let c = core();
    let cookie = sign_in(&c);
    sign_in(&c);
    c.db()
        .execute(
            "UPDATE login_sessions SET passkey_id = x'01', passkey_key = x'02', passkey_alg = -7,
                                       passkey_count = 3",
            [],
        )
        .unwrap();
    c.set_password("another password");
    let n: i64 = c
        .db()
        .query_row("SELECT COUNT(*) FROM login_sessions", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 0);
    let r = with_cookie(&c, "GET", "/api/sessions", &cookie);
    assert_eq!(r.status, 401, "{}", r.body);
    assert_eq!(r.code(), "UNAUTHORIZED");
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

/// `unlock_failures` of every sign-in.
fn failures(c: &TestCore) -> Vec<i64> {
    c.db()
        .prepare("SELECT unlock_failures FROM login_sessions")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn sign_ins(c: &TestCore) -> i64 {
    c.db()
        .query_row("SELECT COUNT(*) FROM login_sessions", [], |r| r.get(0))
        .unwrap()
}

fn assert_wrong(r: &Resp, left: &str) {
    assert_eq!(r.status, 401, "{}", r.body);
    assert_eq!(r.code(), "WRONG_PASSWORD");
    assert_eq!(
        r.json()["error"]["message"],
        format!("Wrong password. {left} left."),
    );
}

fn assert_signed_out(r: &Resp) {
    assert_eq!(r.status, 401, "{}", r.body);
    assert_eq!(r.code(), "UNLOCK_SIGNED_OUT");
    assert_eq!(
        r.json()["error"]["message"],
        "Too many wrong passwords. You've been signed out."
    );
    let set = r.header("set-cookie").unwrap();
    assert!(set.contains("Max-Age=0"), "{set}");
}

/// Four wrong passwords, each answered with what is left.
fn four_wrong(c: &TestCore, cookie: &str) {
    for left in ["4 attempts", "3 attempts", "2 attempts", "1 attempt"] {
        assert_wrong(&unlock(c, cookie, "wrong"), left);
    }
}

#[test]
fn unlock_when_not_locked_still_checks() {
    let c = core();
    let cookie = sign_in(&c);
    assert_wrong(&unlock(&c, &cookie, "wrong"), "4 attempts");
    assert_eq!(failures(&c), [1]);
    let r = with_cookie(&c, "GET", "/api/sessions", &cookie);
    assert_eq!(r.status, 200, "{}", r.body);

    // Right: the count goes back to 0, and it counts as use.
    c.clock.advance(100);
    let r = unlock(&c, &cookie, PASSWORD);
    assert_eq!(r.status, 204, "{}", r.body);
    assert_eq!(failures(&c), [0]);
    assert_eq!(last_used_at(&c), Some(START + 100));
    c.clock.advance(LOCK_AFTER - 1);
    let r = with_cookie(&c, "GET", "/api/sessions", &cookie);
    assert_eq!(r.status, 200, "{}", r.body);

    // Five wrong ones end the sign-in, locked or not (still unlocked here).
    four_wrong(&c, &cookie);
    assert_eq!(state(&c, &cookie)["locked"], false);
    assert_signed_out(&unlock(&c, &cookie, "wrong"));
    assert_eq!(sign_ins(&c), 0);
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

#[test]
fn four_wrong_passwords_count_down() {
    let c = core();
    let cookie = sign_in(&c);
    with_cookie(&c, "POST", "/api/lock", &cookie);
    for (n, left) in ["4 attempts", "3 attempts", "2 attempts", "1 attempt"]
        .iter()
        .enumerate()
    {
        assert_wrong(&unlock(&c, &cookie, "wrong"), left);
        assert_eq!(failures(&c), [n as i64 + 1]);
        assert_locked(&with_cookie(&c, "GET", "/api/sessions", &cookie), left);
    }
}

#[test]
fn the_fifth_wrong_password_signs_out() {
    let c = core();
    let cookie = sign_in(&c);
    with_cookie(&c, "POST", "/api/lock", &cookie);
    four_wrong(&c, &cookie);
    assert_signed_out(&unlock(&c, &cookie, "wrong"));
    assert_eq!(sign_ins(&c), 0);
    let r = with_cookie(&c, "GET", "/api/sessions", &cookie);
    assert_eq!(r.status, 401, "{}", r.body);
    assert_eq!(r.code(), "UNAUTHORIZED");
    // Even the right password is too late.
    let r = unlock(&c, &cookie, PASSWORD);
    assert_eq!(r.code(), "UNAUTHORIZED");
}

#[test]
fn the_count_survives_a_restart() {
    let mut c = core();
    let cookie = sign_in(&c);
    four_wrong(&c, &cookie);
    c.restart();
    let cookie = renamed(&c, &cookie);
    assert_signed_out(&unlock(&c, &cookie, "wrong"));
    assert_eq!(sign_ins(&c), 0);
}

#[test]
fn each_device_counts_its_own() {
    let c = core();
    let one = sign_in(&c);
    let two = sign_in(&c);
    four_wrong(&c, &one);
    four_wrong(&c, &two);
    assert_eq!(failures(&c), [4, 4]);
    assert_eq!(state(&c, &one)["signedIn"], true);
    assert_eq!(state(&c, &two)["signedIn"], true);
}

#[test]
fn a_success_resets_the_count() {
    let c = core();
    let cookie = sign_in(&c);
    for _ in 0..3 {
        unlock(&c, &cookie, "wrong");
    }
    assert_eq!(unlock(&c, &cookie, PASSWORD).status, 204);
    four_wrong(&c, &cookie);
    assert_eq!(failures(&c), [4]);
    assert_eq!(state(&c, &cookie)["signedIn"], true);
}

#[test]
fn parallel_wrong_passwords_are_counted_first() {
    let c = core();
    let cookie = sign_in(&c);
    let port = c.port;
    let body = serde_json::json!({ "password": "wrong" }).to_string();
    let threads: Vec<_> = (0..6)
        .map(|_| {
            let (body, cookie) = (body.clone(), cookie.clone());
            std::thread::spawn(move || {
                common::req(
                    port,
                    "POST",
                    "/api/unlock",
                    &[("Cookie", &cookie), JSON],
                    Some(&body),
                )
            })
        })
        .collect();
    let codes: Vec<String> = threads
        .into_iter()
        .map(|t| {
            let r = t.join().unwrap();
            assert_eq!(r.status, 401, "{}", r.body);
            r.code()
        })
        .collect();
    let count = |code: &str| codes.iter().filter(|c| *c == code).count();
    assert_eq!(count("WRONG_PASSWORD"), 4, "{codes:?}");
    assert!(count("UNLOCK_SIGNED_OUT") >= 1, "{codes:?}");
    assert_eq!(
        count("UNLOCK_SIGNED_OUT") + count("UNAUTHORIZED"),
        2,
        "{codes:?}"
    );
    assert_eq!(sign_ins(&c), 0);
}

#[test]
fn unlock_and_sign_in_count_apart() {
    let c = core();
    let cookie = sign_in(&c);
    four_wrong(&c, &cookie);
    let login = |password: &str| {
        let body = serde_json::json!({ "password": password }).to_string();
        c.req("POST", "/api/auth/login", &[JSON], Some(&body))
    };
    let r = login("wrong");
    assert_eq!(r.status, 401, "{}", r.body);
    assert_eq!(r.code(), "WRONG_PASSWORD");
    assert_eq!(r.json()["error"]["message"], "Wrong password.");

    // The sign-in page locks after 5; unlocking still works.
    for _ in 0..4 {
        login("wrong");
    }
    assert_eq!(login(PASSWORD).status, 429);
    let r = unlock(&c, &cookie, PASSWORD);
    assert_eq!(r.status, 204, "{}", r.body);
}

#[test]
fn unlock_body_checks() {
    let c = core();
    let cookie = sign_in(&c);
    let long = serde_json::json!({ "password": "a".repeat(1025) }).to_string();
    for (body, message) in [
        ("not json", "The body must be a JSON object."),
        (r#"{"password": 5}"#, "\"password\" must be a string."),
        ("{}", "\"password\" must be a string."),
        (
            long.as_str(),
            "\"password\" must be at most 1024 characters.",
        ),
    ] {
        let r = c.req(
            "POST",
            "/api/unlock",
            &[("Cookie", &cookie), JSON],
            Some(body),
        );
        assert_eq!(r.status, 400, "{body}: {}", r.body);
        assert_eq!(r.code(), "BAD_REQUEST");
        assert_eq!(r.json()["error"]["message"], message);
    }
    // Not counted.
    assert_eq!(failures(&c), [0]);
}

#[test]
fn unlock_is_browser_only() {
    let c = core();
    let body = serde_json::json!({ "password": PASSWORD }).to_string();
    let r = c.req(
        "POST",
        "/api/unlock",
        &[("Authorization", &c.bearer()), JSON],
        Some(&body),
    );
    assert_browser_only(&r, "/api/unlock");
}
