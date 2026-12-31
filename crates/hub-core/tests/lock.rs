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
    let ticket = common::launch(&c, "S1", &c.data_dir());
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
    let r = with_cookie(&c, "POST", "/api/activity", &cookie);
    assert_eq!(r.status, 204, "{}", r.body);
    c.clock.advance(200);
    let r = with_cookie(&c, "GET", "/api/sessions", &cookie);
    assert_eq!(r.status, 200, "{}", r.body);

    c.clock.advance(LOCK_AFTER);
    let before = last_used_at(&c);
    assert_locked(&with_cookie(&c, "POST", "/api/activity", &cookie), "locked");
    assert_eq!(last_used_at(&c), before);
    assert_locked(&with_cookie(&c, "GET", "/api/sessions", &cookie), "still");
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

    c.clock.advance(100);
    let r = unlock(&c, &cookie, PASSWORD);
    assert_eq!(r.status, 204, "{}", r.body);
    assert_eq!(failures(&c), [0]);
    assert_eq!(last_used_at(&c), Some(START + 100));
    c.clock.advance(LOCK_AFTER - 1);
    let r = with_cookie(&c, "GET", "/api/sessions", &cookie);
    assert_eq!(r.status, 200, "{}", r.body);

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

    for _ in 0..4 {
        login("wrong");
    }
    assert_eq!(login(PASSWORD).status, 429);
    let r = unlock(&c, &cookie, PASSWORD);
    assert_eq!(r.status, 204, "{}", r.body);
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
