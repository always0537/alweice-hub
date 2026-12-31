use tokio::task::JoinSet;

use super::*;
use crate::rig::{PROBE, Rig};
use crate::testing::{App, JSON, PASSWORD, Resp, START};

const MONTH: i64 = 30 * 24 * 60 * 60;

fn session_row(rig: &Rig) -> Option<(i64, i64)> {
    rig.db()
        .query_row(
            "SELECT expires_at, extended_at FROM login_sessions",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .unwrap()
}

async fn probe(app: &App, cookie: &str) -> Resp {
    app.as_browser("GET", PROBE, cookie).await
}

async fn signed_in(app: &App, cookie: &str) -> bool {
    let r = app.as_browser("GET", STATE_PATH, cookie).await;
    r.json()["signedIn"].as_bool().unwrap()
}

#[tokio::test]
async fn wrong_password_is_401() {
    let rig = Rig::new();
    let r = rig.app.login("not the password").await;
    assert_eq!(r.status, 401);
    assert_eq!(r.code(), "WRONG_PASSWORD");
    assert_eq!(r.json()["error"]["message"], "Wrong password.");
    assert_eq!(r.header("set-cookie"), None);
    assert_eq!(rig.sign_ins(), 0);
}

#[tokio::test]
async fn use_extends_the_sign_in_at_most_once_a_minute() {
    let rig = Rig::new();
    let cookie = rig.app.sign_in().await;
    assert_eq!(session_row(&rig), Some((START + MONTH, START)));

    rig.clock.advance(59);
    let r = probe(&rig.app, &cookie).await;
    assert_eq!(r.status, 200);
    assert_eq!(r.header("set-cookie"), None);
    assert_eq!(session_row(&rig), Some((START + MONTH, START)));

    rig.clock.advance(2);
    let now = START + 61;
    let r = probe(&rig.app, &cookie).await;
    assert_eq!(r.status, 200);
    let set = r.header("set-cookie").unwrap();
    assert!(set.starts_with(&format!("{cookie};")), "{set}");
    assert!(set.contains("Max-Age=2592000"), "{set}");
    assert_eq!(session_row(&rig), Some((now + MONTH, now)));

    rig.clock.advance(61);
    let r = rig.app.as_browser("GET", STATE_PATH, &cookie).await;
    assert_eq!(r.cookie(), cookie);
    assert_eq!(session_row(&rig), Some((now + 61 + MONTH, now + 61)));
}

#[tokio::test]
async fn an_expired_sign_in_is_401_and_cleaned_up() {
    let rig = Rig::new();
    let cookie = rig.app.sign_in().await;
    rig.db()
        .execute("UPDATE login_sessions SET expires_at = ?1", [START - 1])
        .unwrap();
    assert_eq!(probe(&rig.app, &cookie).await.status, 401);
    assert_eq!(session_row(&rig), None);
}

#[tokio::test]
async fn thirty_days_without_use_signs_out() {
    let rig = Rig::new();
    let cookie = rig.app.sign_in().await;
    rig.clock.advance(MONTH - 1);
    assert!(signed_in(&rig.app, &cookie).await);
    let extended_by_that_use = START + MONTH - 1 + MONTH;
    assert_eq!(session_row(&rig).unwrap().0, extended_by_that_use);
    rig.clock.advance(MONTH);
    assert!(!signed_in(&rig.app, &cookie).await);
}

#[tokio::test]
async fn signing_in_removes_expired_sign_ins() {
    let rig = Rig::new();
    rig.db()
        .execute(
            "INSERT INTO login_sessions (id_hash, expires_at, extended_at) VALUES ('old', ?1, 0)",
            [START],
        )
        .unwrap();
    let cookie = rig.app.sign_in().await;
    let ids: Vec<String> = rig
        .db()
        .prepare("SELECT id_hash FROM login_sessions")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(ids, [sha256_hex(cookie.split_once('=').unwrap().1)]);
}

#[tokio::test(flavor = "multi_thread")]
async fn five_wrong_passwords_lock_sign_in_for_a_minute() {
    let rig = Rig::new();
    let mut guesses = JoinSet::new();
    for _ in 0..20 {
        let app = rig.app.clone();
        guesses.spawn(async move { app.login("wrong password").await.status });
    }
    let statuses = guesses.join_all().await;
    let count = |status: u16| statuses.iter().filter(|s| **s == status).count();
    assert_eq!((count(401), count(429)), (5, 15), "{statuses:?}");

    let r = rig.app.login(PASSWORD).await;
    assert_eq!(r.status, 429);
    assert_eq!(r.code(), "TOO_MANY_ATTEMPTS");
    assert_eq!(
        r.json()["error"]["message"],
        "Too many attempts. Try again in a minute."
    );
    rig.clock.advance(59);
    assert_eq!(rig.app.login(PASSWORD).await.status, 429);
    rig.clock.advance(1);
    assert_eq!(rig.app.login(PASSWORD).await.status, 204);
}

#[tokio::test]
async fn a_success_resets_the_count() {
    let rig = Rig::new();
    for _ in 0..2 {
        for _ in 0..4 {
            assert_eq!(rig.app.login("wrong password").await.status, 401);
        }
        assert_eq!(rig.app.login(PASSWORD).await.status, 204);
    }
}

#[tokio::test]
async fn the_token_passes_the_gate() {
    let rig = Rig::new();
    let bearer = rig.app.bearer();
    let with = async |path: &str, authorization: &str| {
        let headers = [("Authorization", authorization)];
        rig.app.req("GET", path, &headers, "").await
    };
    assert_eq!(with(PROBE, &bearer).await.status, 200);
    for wrong in ["Bearer nope", "Bearer", "Bearer ", "Basic abc"] {
        assert_eq!(with(PROBE, wrong).await.status, 401, "{wrong}");
    }
    assert_eq!(with(STATE_PATH, &bearer).await.json()["signedIn"], false);
}

#[tokio::test]
async fn bad_login_bodies_are_400() {
    let rig = Rig::new();
    for body in [
        "not json".to_string(),
        "{}".to_string(),
        r#"{"password": 5}"#.to_string(),
        json!({ "password": "a".repeat(1025) }).to_string(),
    ] {
        let shown = format!("{body:.40}");
        let r = rig.app.req("POST", LOGIN_PATH, &[JSON], body).await;
        assert_eq!(r.status, 400, "{shown}");
        assert_eq!(r.code(), "BAD_REQUEST", "{shown}");
    }
    assert_eq!(rig.app.login(&"密".repeat(1024)).await.status, 401);
}

#[tokio::test]
async fn a_dead_cookie_is_cleared() {
    let rig = Rig::new();
    let cookie = rig.app.sign_in().await;
    let r = rig.app.as_browser("POST", LOGOUT_PATH, &cookie).await;
    assert_eq!(r.status, 204);
    let r = probe(&rig.app, &cookie).await;
    assert_eq!(r.status, 401);
    assert!(r.header("set-cookie").unwrap().contains("Max-Age=0"));
    let r = rig.app.get(PROBE).await;
    assert_eq!(r.status, 401);
    assert_eq!(r.header("set-cookie"), None);
}

#[tokio::test]
async fn signing_in_again_replaces_the_browser_s_sign_in() {
    let rig = Rig::new();
    let old = rig.app.sign_in().await;
    let body = json!({ "password": PASSWORD }).to_string();
    let headers = [JSON, ("Cookie", old.as_str())];
    let r = rig.app.req("POST", LOGIN_PATH, &headers, body).await;
    assert_eq!(r.status, 204);
    let new = r.cookie();
    assert_ne!(new, old);
    assert_eq!(probe(&rig.app, &old).await.status, 401);
    assert_eq!(probe(&rig.app, &new).await.status, 200);
    assert_eq!(rig.sign_ins(), 1);
}
