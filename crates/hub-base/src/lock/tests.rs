use super::device::{MAX_NAME_CHARS, PasskeyOrigin, truncate_name};
use tokio::task::JoinSet;

use super::*;
use crate::auth::sha256_hex;
use crate::config::ProxyOrigin;
use crate::rig::{PROBE, Rig};
use crate::testing::{App, JSON, PASSWORD, Resp, START, while_writing};

#[test]
fn device_names() {
    let cases = [
        (
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
            "Chrome on Windows",
        ),
        (
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0",
            "Edge on Windows",
        ),
        (
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:133.0) Gecko/20100101 Firefox/133.0",
            "Firefox on Windows",
        ),
        (
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Safari/605.1.15",
            "Safari on Mac",
        ),
        (
            "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Mobile/15E148 Safari/604.1",
            "Safari on iPhone",
        ),
        (
            "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) CriOS/131.0.6778.73 Mobile/15E148 Safari/604.1",
            "Chrome on iPhone",
        ),
        (
            "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) EdgiOS/131.0.2903.68 Version/18.0 Mobile/15E148 Safari/604.1",
            "Edge on iPhone",
        ),
        (
            "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) FxiOS/133.0 Mobile/15E148 Safari/605.1.15",
            "Firefox on iPhone",
        ),
        (
            "Mozilla/5.0 (iPad; CPU OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Mobile/15E148 Safari/604.1",
            "Safari on iPad",
        ),
        (
            "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36",
            "Chrome on Android",
        ),
        (
            "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36 EdgA/131.0.0.0",
            "Edge on Android",
        ),
        (
            "Mozilla/5.0 (Android 14; Mobile; rv:133.0) Gecko/133.0 Firefox/133.0",
            "Firefox on Android",
        ),
        (
            "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
            "Chrome on Linux",
        ),
        ("curl/8.5.0", "Browser on Unknown OS"),
        ("", "Browser on Unknown OS"),
    ];
    for (ua, name) in cases {
        assert_eq!(device_name(ua), name, "{ua}");
    }
    let long = "裝".repeat(MAX_NAME_CHARS + 5);
    assert_eq!(truncate_name(&long), "裝".repeat(MAX_NAME_CHARS));
    assert_eq!(truncate_name("Chrome on Windows"), "Chrome on Windows");
}

fn proxies(raws: &[&str]) -> Vec<ProxyOrigin> {
    raws.iter()
        .map(|r| ProxyOrigin::parse(r).unwrap())
        .collect()
}

#[test]
fn passkey_origins() {
    let port = 7801;
    let p = proxies(&[
        "https://hub.example.ts.net",
        "https://hub.example:8443",
        "http://mypc.lan:8080",
        "http://192.168.1.103:8080",
        "https://10.0.0.5",
    ]);
    let yes = |origin: &str, rp_id: &str| PasskeyOrigin::Yes {
        origin: origin.to_string(),
        rp_id: rp_id.to_string(),
    };
    for (host, expected) in [
        ("localhost:7801", yes("http://localhost:7801", "localhost")),
        ("LocalHost:7801", yes("http://localhost:7801", "localhost")),
        ("127.0.0.1:7801", PasskeyOrigin::UseLocalhost),
        (
            "hub.example.ts.net",
            yes("https://hub.example.ts.net", "hub.example.ts.net"),
        ),
        (
            "hub.example.ts.net:443",
            yes("https://hub.example.ts.net", "hub.example.ts.net"),
        ),
        (
            "Hub.Example:8443",
            yes("https://hub.example:8443", "hub.example"),
        ),
        ("mypc.lan:8080", PasskeyOrigin::NeedsHttps),
        ("192.168.1.103:8080", PasskeyOrigin::NeedsHostname),
        ("10.0.0.5", PasskeyOrigin::NeedsHostname),
        ("other.example", PasskeyOrigin::NeedsHttps),
        ("hub.example", PasskeyOrigin::NeedsHttps),
    ] {
        assert_eq!(passkey_origin(Some(host), port, &p), expected, "{host}");
    }
    assert_eq!(passkey_origin(None, port, &p), PasskeyOrigin::NeedsHttps);

    let available: Vec<&str> = [
        yes("http://localhost:1", "localhost"),
        PasskeyOrigin::UseLocalhost,
        PasskeyOrigin::NeedsHttps,
        PasskeyOrigin::NeedsHostname,
    ]
    .iter()
    .map(PasskeyOrigin::available)
    .collect();
    assert_eq!(
        available,
        ["yes", "use_localhost", "needs_https", "needs_hostname"]
    );
}

fn last_used_at(rig: &Rig, cookie: &str) -> Option<i64> {
    let id_hash = sha256_hex(cookie.split_once('=').unwrap().1);
    rig.db()
        .query_row(
            "SELECT last_used_at FROM login_sessions WHERE id_hash = ?1",
            [id_hash],
            |r| r.get(0),
        )
        .unwrap()
}

#[tokio::test]
async fn background_requests_do_not_move_last_used() {
    let rig = Rig::new();
    let this = rig.app.sign_in().await;
    let other = rig.app.sign_in().await;
    rig.clock.advance(120);
    for path in [PROBE, STATE_PATH] {
        let r = rig.app.as_browser("GET", path, &other).await;
        assert_eq!(r.status, 200, "{path}: {}", r.body);
    }
    assert_eq!(last_used_at(&rig, &other), Some(START));
    let r = rig.app.as_browser("POST", ACTIVITY_PATH, &other).await;
    assert_eq!(r.status, 204, "{}", r.body);
    assert_eq!(last_used_at(&rig, &other), Some(START + 120));
    assert_eq!(last_used_at(&rig, &this), Some(START));
}

const EVENTS_PATH: &str = "/api/events";

async fn probe(rig: &Rig, cookie: &str) -> Resp {
    rig.app.as_browser("GET", PROBE, cookie).await
}

async fn state(rig: &Rig, cookie: &str) -> Value {
    let r = rig.app.as_browser("GET", STATE_PATH, cookie).await;
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()
}

async fn lock_it(rig: &Rig, cookie: &str) {
    let r = rig.app.as_browser("POST", LOCK_PATH, cookie).await;
    assert_eq!(r.status, 204, "{}", r.body);
}

async fn unlock_at(app: &App, cookie: &str, password: &str) -> Resp {
    let headers = [("Cookie", cookie), JSON];
    let body = json!({ "password": password }).to_string();
    app.req("POST", UNLOCK_PATH, &headers, body).await
}

async fn unlock(rig: &Rig, cookie: &str, password: &str) -> Resp {
    unlock_at(&rig.app, cookie, password).await
}

fn failures(rig: &Rig) -> Vec<i64> {
    rig.db()
        .prepare("SELECT unlock_failures FROM login_sessions")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[track_caller]
fn assert_error(r: &Resp, status: u16, code: &str, message: &str) {
    assert_eq!(r.status, status, "{}", r.body);
    assert_eq!(r.code(), code);
    assert_eq!(r.json()["error"]["message"], message);
}

#[track_caller]
fn assert_locked(r: &Resp) {
    assert_error(r, 423, "LOCKED", "The Hub is locked.");
}

#[track_caller]
fn assert_wrong(r: &Resp, left: &str) {
    let message = format!("Wrong password. {left} left.");
    assert_error(r, 401, "WRONG_PASSWORD", &message);
}

#[track_caller]
fn assert_signed_out(r: &Resp) {
    let message = "Too many wrong passwords. You've been signed out.";
    assert_error(r, 401, "UNLOCK_SIGNED_OUT", message);
    let set = r.header("set-cookie").unwrap();
    assert!(set.contains("Max-Age=0"), "{set}");
}

const COUNTDOWN: [&str; 4] = ["4 attempts", "3 attempts", "2 attempts", "1 attempt"];

async fn four_wrong(rig: &Rig, cookie: &str) {
    for left in COUNTDOWN {
        assert_wrong(&unlock(rig, cookie, "wrong").await, left);
    }
}

#[tokio::test]
async fn idle_locks_at_lock_after_secs() {
    let rig = Rig::new();
    let cookie = rig.app.sign_in().await;
    rig.clock.advance(299);
    assert_eq!(probe(&rig, &cookie).await.status, 200);
    rig.clock.advance(1);
    assert_locked(&probe(&rig, &cookie).await);
}

#[tokio::test]
async fn state_is_not_activity() {
    let rig = Rig::new();
    let cookie = rig.app.sign_in().await;
    rig.clock.advance(299);
    assert_eq!(state(&rig, &cookie).await["locked"], false);
    rig.clock.advance(1);
    assert_eq!(state(&rig, &cookie).await["locked"], true);
    assert_locked(&probe(&rig, &cookie).await);
}

#[tokio::test]
async fn activity_keeps_it_unlocked() {
    let rig = Rig::new();
    let cookie = rig.app.sign_in().await;
    rig.clock.advance(200);
    for _ in 0..2 {
        let r = rig.app.as_browser("POST", ACTIVITY_PATH, &cookie).await;
        assert_eq!(r.status, 204, "{}", r.body);
    }
    rig.clock.advance(200);
    assert_eq!(probe(&rig, &cookie).await.status, 200);

    rig.clock.advance(300);
    assert_locked(&rig.app.as_browser("POST", ACTIVITY_PATH, &cookie).await);
    assert_eq!(last_used_at(&rig, &cookie), Some(START + 200));
    assert_locked(&probe(&rig, &cookie).await);
}

#[tokio::test]
async fn background_requests_are_not_use() {
    let rig = Rig::new();
    let cookie = rig.app.sign_in().await;
    rig.clock.advance(120);
    assert_eq!(probe(&rig, &cookie).await.status, 200);
    state(&rig, &cookie).await;
    assert_eq!(last_used_at(&rig, &cookie), Some(START));
    let id_hash = sha256_hex(cookie.split_once('=').unwrap().1);
    let deadline = rig.auth.locks.deadline(&id_hash, LOCK_AFTER_SECS);
    assert_eq!(deadline, Some(START + 300));
}

#[tokio::test]
async fn a_restart_locks_every_sign_in() {
    let rig = Rig::new();
    let cookie = rig.app.sign_in().await;
    assert_eq!(state(&rig, &cookie).await["locked"], false);
    let rig = rig.restarted();
    let s = state(&rig, &cookie).await;
    assert_eq!((&s["signedIn"], &s["locked"]), (&true.into(), &true.into()));
    assert_locked(&probe(&rig, &cookie).await);
}

#[tokio::test]
async fn the_token_is_never_locked() {
    let rig = Rig::new();
    let cookie = rig.app.sign_in().await;
    lock_it(&rig, &cookie).await;
    assert_locked(&probe(&rig, &cookie).await);
    let headers = [("Authorization", &*rig.app.bearer())];
    let r = rig.app.req("GET", PROBE, &headers, "").await;
    assert_eq!(r.status, 200, "{}", r.body);
}

#[tokio::test]
async fn mcp_is_never_locked() {
    let rig = Rig::new();
    let cookie = rig.app.sign_in().await;
    lock_it(&rig, &cookie).await;
    for who in [("Authorization", "Bearer a-session"), ("Cookie", &cookie)] {
        let r = rig.app.req("POST", "/mcp", &[who, JSON], "{}").await;
        assert_eq!((r.status, r.body.as_str()), (200, "mcp"), "{who:?}");
    }
}

#[tokio::test]
async fn a_locked_browser_cannot_open_events() {
    let rig = Rig::new();
    let cookie = rig.app.sign_in().await;
    let origin = format!("http://127.0.0.1:{}", rig.app.port);
    let upgrade = [
        ("Cookie", cookie.as_str()),
        ("Origin", &origin),
        ("Connection", "Upgrade"),
        ("Upgrade", "websocket"),
    ];
    let r = rig.app.req("GET", EVENTS_PATH, &upgrade, "").await;
    assert_eq!((r.status, r.body.as_str()), (200, "events"));
    lock_it(&rig, &cookie).await;
    assert_locked(&rig.app.req("GET", EVENTS_PATH, &upgrade, "").await);
}

#[tokio::test]
async fn the_lock_routes_are_for_a_browser_only() {
    let rig = Rig::new();
    let headers = [("Authorization", &*rig.app.bearer()), JSON];
    let body = json!({ "password": PASSWORD }).to_string();
    for path in [ACTIVITY_PATH, LOCK_PATH, UNLOCK_PATH] {
        let r = rig.app.req("POST", path, &headers, body.clone()).await;
        let message = "This is only for a signed-in browser.";
        assert_error(&r, 403, "BROWSER_ONLY", message);
    }
}

#[tokio::test]
async fn unlock_when_not_locked_still_checks() {
    let rig = Rig::new();
    let cookie = rig.app.sign_in().await;
    assert_wrong(&unlock(&rig, &cookie, "wrong").await, "4 attempts");
    assert_eq!(failures(&rig), [1]);
    assert_eq!(probe(&rig, &cookie).await.status, 200);

    rig.clock.advance(100);
    let r = unlock(&rig, &cookie, PASSWORD).await;
    assert_eq!(r.status, 204, "{}", r.body);
    assert_eq!(failures(&rig), [0]);
    assert_eq!(last_used_at(&rig, &cookie), Some(START + 100));
    rig.clock.advance(299);
    assert_eq!(probe(&rig, &cookie).await.status, 200);

    four_wrong(&rig, &cookie).await;
    assert_eq!(state(&rig, &cookie).await["locked"], false);
    assert_signed_out(&unlock(&rig, &cookie, "wrong").await);
    assert_eq!(rig.sign_ins(), 0);
}

#[tokio::test]
async fn four_wrong_passwords_count_down() {
    let rig = Rig::new();
    let cookie = rig.app.sign_in().await;
    lock_it(&rig, &cookie).await;
    for (left, counted) in COUNTDOWN.into_iter().zip(1..) {
        assert_wrong(&unlock(&rig, &cookie, "wrong").await, left);
        assert_eq!(failures(&rig), [counted]);
        assert_locked(&probe(&rig, &cookie).await);
    }
}

#[tokio::test]
async fn the_fifth_wrong_password_signs_out() {
    let rig = Rig::new();
    let cookie = rig.app.sign_in().await;
    lock_it(&rig, &cookie).await;
    four_wrong(&rig, &cookie).await;
    assert_signed_out(&unlock(&rig, &cookie, "wrong").await);
    assert_eq!(rig.sign_ins(), 0);
    let r = probe(&rig, &cookie).await;
    assert_error(&r, 401, "UNAUTHORIZED", "Sign in first.");
    let r = unlock(&rig, &cookie, PASSWORD).await;
    assert_error(&r, 401, "UNAUTHORIZED", "Sign in first.");
}

#[tokio::test]
async fn the_count_survives_a_restart() {
    let rig = Rig::new();
    let cookie = rig.app.sign_in().await;
    four_wrong(&rig, &cookie).await;
    let rig = rig.restarted();
    assert_signed_out(&unlock(&rig, &cookie, "wrong").await);
    assert_eq!(rig.sign_ins(), 0);
}

#[tokio::test]
async fn each_device_counts_its_own() {
    let rig = Rig::new();
    let one = rig.app.sign_in().await;
    let two = rig.app.sign_in().await;
    four_wrong(&rig, &one).await;
    four_wrong(&rig, &two).await;
    assert_eq!(failures(&rig), [4, 4]);
    assert_eq!(state(&rig, &one).await["signedIn"], true);
    assert_eq!(state(&rig, &two).await["signedIn"], true);
}

#[tokio::test]
async fn a_success_resets_the_count() {
    let rig = Rig::new();
    let cookie = rig.app.sign_in().await;
    for _ in 0..3 {
        unlock(&rig, &cookie, "wrong").await;
    }
    assert_eq!(unlock(&rig, &cookie, PASSWORD).await.status, 204);
    four_wrong(&rig, &cookie).await;
    assert_eq!(failures(&rig), [4]);
    assert_eq!(state(&rig, &cookie).await["signedIn"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn parallel_wrong_passwords_are_counted_first() {
    let rig = Rig::new();
    let cookie = rig.app.sign_in().await;
    let mut guesses = JoinSet::new();
    for _ in 0..6 {
        let (app, cookie) = (rig.app.clone(), cookie.clone());
        guesses.spawn(async move {
            let r = unlock_at(&app, &cookie, "wrong").await;
            assert_eq!(r.status, 401, "{}", r.body);
            r.code()
        });
    }
    let codes = guesses.join_all().await;
    let count = |code: &str| codes.iter().filter(|c| *c == code).count();
    assert_eq!(count("WRONG_PASSWORD"), 4, "{codes:?}");
    let signed_out = count("UNLOCK_SIGNED_OUT");
    assert!(signed_out >= 1, "{codes:?}");
    assert_eq!(signed_out + count("UNAUTHORIZED"), 2, "{codes:?}");
    assert_eq!(rig.sign_ins(), 0);
}

#[tokio::test]
async fn unlock_and_sign_in_count_apart() {
    let rig = Rig::new();
    let cookie = rig.app.sign_in().await;
    four_wrong(&rig, &cookie).await;
    for _ in 0..5 {
        let r = rig.app.login("wrong").await;
        assert_error(&r, 401, "WRONG_PASSWORD", "Wrong password.");
    }
    assert_eq!(rig.app.login(PASSWORD).await.status, 429);
    let r = unlock(&rig, &cookie, PASSWORD).await;
    assert_eq!(r.status, 204, "{}", r.body);
}

#[tokio::test]
async fn a_wrong_unlock_is_counted_while_another_connection_writes() {
    let rig = Rig::new();
    let cookie = rig.app.sign_in().await;
    let r = while_writing(rig.dir(), unlock(&rig, &cookie, "wrong")).await;
    assert_wrong(&r, "4 attempts");
    assert_eq!(failures(&rig), [1]);
}
