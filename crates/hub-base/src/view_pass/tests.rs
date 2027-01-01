use axum::body::Body;
use axum::http::Uri;
use axum::routing::any;
use serde_json::{Value, json};

use super::*;
use crate::auth::{LOGOUT_PATH, SESSION_SECS, set_password, sha256_hex};
use crate::lock::{LOCK_AFTER_SECS, LOCK_PATH};
use crate::paths::{PathMatch, PathRule};
use crate::rig::Rig;
use crate::testing::{App, JSON, Resp};

const HERE: &str = "/api/pictures/p1/view";
const THERE: &str = "/api/machines/m1/api/pictures/p1/view";

async fn routed(uri: Uri, auth: Option<Extension<Auth>>) -> String {
    let caller = match auth {
        Some(Extension(Auth::Cookie { id_hash })) => id_hash,
        Some(Extension(Auth::Bearer)) => "bearer".to_string(),
        None => "nobody".to_string(),
    };
    format!("{} for {caller}", uri.path())
}

fn sign_in_of(cookie: &str) -> String {
    sha256_hex(cookie.split_once('=').unwrap().1)
}

fn with_pass(path: &str, pass: &str) -> String {
    format!("{path}?pass={pass}")
}

#[track_caller]
fn assert_routed(r: &Resp, path: &str, caller: &str) {
    assert_eq!(r.status, 200, "{path}: {}", r.body);
    assert_eq!(r.body, format!("{path} for {caller}"));
}

#[track_caller]
fn assert_expired(r: &Resp, what: &str) {
    assert_eq!(r.status, 403, "{what}: {}", r.body);
    assert!(
        r.body
            .contains("This link has expired. Open the picture again from the conversation."),
        "{what}: {}",
        r.body
    );
}

struct Pictures {
    rig: Rig,
    app: App,
}

impl Pictures {
    fn new() -> Pictures {
        let rig = Rig::new();
        let rules = PathRules::new(vec![PathRule {
            view_pass: true,
            ..PathRule::new(PathMatch::Segments(&["api", "pictures", "*", "view"]))
        }]);
        let routes = Router::new().route("/api/{*rest}", any(routed));
        let app = App::new(routes, &rig.auth, rules, None);
        Pictures { rig, app }
    }

    async fn ask(&self, headers: &[(&str, &str)], body: Value) -> Resp {
        let headers = [headers, &[JSON]].concat();
        self.app
            .req("POST", VIEW_PASS_PATH, &headers, body.to_string())
            .await
    }

    async fn pass(&self, cookie: &str, path: &str) -> String {
        let r = self
            .ask(&[("Cookie", cookie)], json!({ "path": path }))
            .await;
        assert_eq!(r.status, 200, "{}", r.body);
        let answer = r.json();
        assert_eq!(answer["expiresIn"], 120);
        assert_eq!(answer.as_object().unwrap().len(), 2, "{answer}");
        answer["pass"].as_str().unwrap().to_string()
    }

    async fn open(&self, path: &str, pass: &str) -> Resp {
        self.app.get(&with_pass(path, pass)).await
    }

    async fn lock(&self, cookie: &str) {
        let r = self.app.as_browser("POST", LOCK_PATH, cookie).await;
        assert_eq!(r.status, 204, "{}", r.body);
    }

    fn is_locked(&self, cookie: &str) -> bool {
        let locks = &self.rig.auth.locks;
        locks.is_locked(&sign_in_of(cookie), self.now(), LOCK_AFTER_SECS)
    }

    fn lock_deadline(&self, cookie: &str) -> Option<i64> {
        let locks = &self.rig.auth.locks;
        locks.deadline(&sign_in_of(cookie), LOCK_AFTER_SECS)
    }

    fn now(&self) -> i64 {
        self.rig.auth.config.clock.now()
    }
}

#[tokio::test]
async fn a_pass_is_given_for_a_picture() {
    let pictures = Pictures::new();
    let cookie = pictures.app.sign_in().await;
    for path in [HERE, THERE] {
        let first = pictures.pass(&cookie, path).await;
        let second = pictures.pass(&cookie, path).await;
        assert_ne!(first, second);
        for pass in [first, second] {
            assert_eq!(pass.len(), 32, "{pass}");
            assert!(
                pass.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
                "{pass}"
            );
            let passes = &pictures.rig.auth.view_passes;
            assert!(passes.sign_in_for(&pass, path, pictures.now()).is_some());
        }
    }
}

#[tokio::test]
async fn other_paths_get_no_pass() {
    let pictures = Pictures::new();
    let cookie = pictures.app.sign_in().await;
    for path in [
        "/api/pictures/p1/view?t=1",
        "/api/pictures/p1?x/view",
        "/api/sessions",
        "/api/pictures/p1",
        "/api/machines/m1/api/sessions",
        "/api/machines//api/pictures/p1/view",
    ] {
        let r = pictures
            .ask(&[("Cookie", &cookie)], json!({ "path": path }))
            .await;
        assert_eq!(r.status, 400, "{path}");
        assert_eq!(r.code(), "BAD_REQUEST", "{path}");
        assert_eq!(
            r.json()["error"]["message"],
            "This path does not take a pass.",
            "{path}"
        );
    }
    for body in [json!({}), json!({ "path": 5 }), json!([HERE])] {
        let r = pictures.ask(&[("Cookie", &cookie)], body.clone()).await;
        assert_eq!(r.status, 400, "{body}");
        assert_eq!(r.code(), "BAD_REQUEST", "{body}");
    }
}

#[tokio::test]
async fn only_a_signed_in_browser_gets_a_pass() {
    let pictures = Pictures::new();
    let body = json!({ "path": HERE });
    let r = pictures.ask(&[], body.clone()).await;
    assert_eq!((r.status, r.code().as_str()), (401, "UNAUTHORIZED"));

    let bearer = pictures.app.bearer();
    let token = ("Authorization", bearer.as_str());
    for headers in [vec![token], vec![token, ("X-Alweice-Via", "browser")]] {
        let r = pictures.ask(&headers, body.clone()).await;
        assert_eq!((r.status, r.code().as_str()), (403, "BROWSER_ONLY"));
    }

    let cookie = pictures.app.sign_in().await;
    pictures.lock(&cookie).await;
    let r = pictures.ask(&[("Cookie", &cookie)], body).await;
    assert_eq!((r.status, r.code().as_str()), (423, "LOCKED"));
}

#[tokio::test]
async fn a_pass_opens_its_page_while_locked() {
    let pictures = Pictures::new();
    let cookie = pictures.app.sign_in().await;
    let caller = sign_in_of(&cookie);
    let locks_at = pictures.lock_deadline(&cookie);
    pictures.rig.clock.advance(LOCK_AFTER_SECS - 60);
    for path in [HERE, THERE] {
        let pass = pictures.pass(&cookie, path).await;
        pictures.rig.clock.advance(60);
        assert!(pictures.is_locked(&cookie));
        let url = with_pass(path, &pass);
        for r in [
            pictures.app.get(&url).await,
            pictures.app.as_browser("GET", &url, &cookie).await,
        ] {
            assert_routed(&r, path, &caller);
            assert_eq!(r.header("set-cookie"), None);
        }
        assert!(pictures.is_locked(&cookie));
        assert_eq!(pictures.lock_deadline(&cookie), locks_at);
        pictures.rig.clock.advance(-60);
    }
}

#[tokio::test]
async fn a_pass_opens_only_its_own_path() {
    let pictures = Pictures::new();
    let cookie = pictures.app.sign_in().await;
    let here = pictures.pass(&cookie, HERE).await;
    let there = pictures.pass(&cookie, THERE).await;
    pictures.lock(&cookie).await;
    for (pass, path) in [
        (&here, "/api/pictures/p2/view"),
        (&here, "/api/pictures/%701/view"),
        (&here, THERE),
        (&there, "/api/machines/m1/api/pictures/p2/view"),
        (&there, "/api/machines/m2/api/pictures/p1/view"),
        (&there, "/api/machines/m1/api/pictures/%701/view"),
        (&there, "/api/machines/%6d1/api/pictures/p1/view"),
        (&there, HERE),
    ] {
        assert_expired(&pictures.open(path, pass).await, path);
        let r = pictures
            .app
            .as_browser("GET", &with_pass(path, pass), &cookie)
            .await;
        assert_expired(&r, path);
    }
    assert_eq!(pictures.open(HERE, &here).await.status, 200);
    assert_eq!(pictures.open(THERE, &there).await.status, 200);
}

#[tokio::test]
async fn a_pass_ends() {
    let pictures = Pictures::new();
    let cookie = pictures.app.sign_in().await;

    let pass = pictures.pass(&cookie, HERE).await;
    pictures.rig.clock.advance(119);
    assert_eq!(pictures.open(HERE, &pass).await.status, 200);
    pictures.rig.clock.advance(1);
    assert_expired(&pictures.open(HERE, &pass).await, "after 120 seconds");

    let first = pictures.pass(&cookie, HERE).await;
    let second = pictures.pass(&cookie, HERE).await;
    for _ in 2..MAX_PASSES {
        pictures.pass(&cookie, HERE).await;
    }
    assert_eq!(pictures.open(HERE, &first).await.status, 200);
    pictures.pass(&cookie, HERE).await;
    assert_expired(&pictures.open(HERE, &first).await, "the 51st came");
    assert_eq!(pictures.open(HERE, &second).await.status, 200);

    for made_up in ["", "x", &"0".repeat(32)] {
        assert_expired(&pictures.open(HERE, made_up).await, made_up);
    }
    let r = pictures.app.get(&format!("{HERE}?pass")).await;
    assert_expired(&r, "no value");
}

#[tokio::test]
async fn a_pass_ends_with_its_sign_in() {
    let pictures = Pictures::new();

    let cookie = pictures.app.sign_in().await;
    let pass = pictures.pass(&cookie, HERE).await;
    let r = pictures.app.as_browser("POST", LOGOUT_PATH, &cookie).await;
    assert_eq!(r.status, 204);
    assert_expired(&pictures.open(HERE, &pass).await, "signed out");

    let cookie = pictures.app.sign_in().await;
    let pass = pictures.pass(&cookie, HERE).await;
    let ends = pictures.now() + 30;
    pictures
        .rig
        .db()
        .execute("UPDATE login_sessions SET expires_at = ?1", [ends])
        .unwrap();
    pictures.rig.clock.advance(29);
    assert_eq!(pictures.open(HERE, &pass).await.status, 200);
    pictures.rig.clock.advance(1);
    assert_expired(&pictures.open(HERE, &pass).await, "sign-in expired");

    let cookie = pictures.app.sign_in().await;
    let pass = pictures.pass(&cookie, HERE).await;
    set_password(&mut pictures.rig.db(), "another password").unwrap();
    assert_expired(&pictures.open(HERE, &pass).await, "password changed");
}

#[tokio::test]
async fn a_pass_counts_only_for_get_on_its_kind_of_path() {
    let pictures = Pictures::new();
    let cookie = pictures.app.sign_in().await;
    let pass = pictures.pass(&cookie, HERE).await;
    pictures.lock(&cookie).await;
    let mut asked = vec![("HEAD", HERE), ("POST", HERE)];
    asked.extend(
        [
            "/api/sessions",
            "/api/pictures/p1",
            "/api/pictures/p1/view/",
            "/api/pictures/p1/view/x",
            "/api/files/raw",
            "/api/events",
            "/api/machines/m1/api/sessions",
        ]
        .map(|path| ("GET", path)),
    );
    for (method, path) in asked {
        let url = with_pass(path, &pass);
        for (headers, status, code) in [
            (vec![JSON], 401, "UNAUTHORIZED"),
            (vec![JSON, ("Cookie", cookie.as_str())], 423, "LOCKED"),
        ] {
            let r = pictures
                .app
                .req(method, &url, &headers, Body::empty())
                .await;
            assert_eq!(r.status, status, "{method} {path}");
            assert_eq!(r.header("content-type"), Some("application/json"));
            if method != "HEAD" {
                assert_eq!(r.code(), code, "{method} {path}");
            }
        }
    }
    assert_eq!(pictures.open(HERE, &pass).await.status, 200);
}

#[tokio::test]
async fn a_bad_pass_changes_nothing_for_a_signed_in_browser() {
    let pictures = Pictures::new();
    let cookie = pictures.app.sign_in().await;
    let url = with_pass(HERE, "nope");
    let r = pictures.app.as_browser("GET", &url, &cookie).await;
    assert_routed(&r, HERE, &sign_in_of(&cookie));
    assert_eq!(r.header("set-cookie"), None);

    pictures.rig.clock.advance(60);
    let r = pictures.app.as_browser("GET", &url, &cookie).await;
    assert_routed(&r, HERE, &sign_in_of(&cookie));
    assert_eq!(r.cookie(), cookie);
}

#[tokio::test]
async fn the_expired_page_keeps_what_the_gate_does() {
    let pictures = Pictures::new();
    let url = with_pass(HERE, "nope");

    let cookie = pictures.app.sign_in().await;
    pictures
        .rig
        .db()
        .execute("DELETE FROM login_sessions", [])
        .unwrap();
    assert!(pictures.lock_deadline(&cookie).is_some());
    let r = pictures.app.as_browser("GET", &url, &cookie).await;
    assert_expired(&r, "a dead cookie");
    assert!(r.header("set-cookie").unwrap().contains("Max-Age=0"));
    assert_eq!(pictures.lock_deadline(&cookie), None);

    let cookie = pictures.app.sign_in().await;
    pictures.lock(&cookie).await;
    pictures.rig.clock.advance(60);
    let r = pictures.app.as_browser("GET", &url, &cookie).await;
    assert_expired(&r, "a locked sign-in");
    assert_eq!(r.cookie(), cookie);
    let age = format!("Max-Age={SESSION_SECS}");
    assert!(r.header("set-cookie").unwrap().contains(&age));
}

#[tokio::test]
async fn the_expired_page() {
    let pictures = Pictures::new();
    let r = pictures.open(HERE, "nope").await;
    assert_expired(&r, HERE);
    for (name, value) in [
        ("content-type", "text/html; charset=utf-8"),
        (
            "content-security-policy",
            "sandbox; default-src 'none'; style-src 'unsafe-inline'; frame-ancestors 'none'",
        ),
        ("cache-control", "no-store"),
        ("x-content-type-options", "nosniff"),
        ("referrer-policy", "no-referrer"),
    ] {
        assert_eq!(r.all(name), [value], "{name}");
    }
    assert!(
        r.body
            .contains(r#"<meta name="viewport" content="width=device-width, initial-scale=1">"#)
    );
    assert!(r.body.contains("font:16px"), "{}", r.body);
}

#[tokio::test]
async fn a_pass_leaves_other_answers_alone() {
    let pictures = Pictures::new();
    let cookie = pictures.app.sign_in().await;
    let pass = pictures.pass(&cookie, HERE).await;

    let bearer = pictures.app.bearer();
    let headers = [("Authorization", bearer.as_str())];
    for pass in [pass.as_str(), "nope"] {
        let url = with_pass(HERE, pass);
        let r = pictures.app.req("GET", &url, &headers, "").await;
        assert_routed(&r, HERE, "bearer");
    }

    let db = pictures.rig.db();
    db.execute_batch("ALTER TABLE login_sessions RENAME TO away")
        .unwrap();
    let r = pictures.open(HERE, &pass).await;
    assert_eq!((r.status, r.code().as_str()), (500, "INTERNAL"));
    db.execute_batch("ALTER TABLE away RENAME TO login_sessions")
        .unwrap();

    db.execute("DELETE FROM auth", []).unwrap();
    for pass in [pass.as_str(), "nope"] {
        let r = pictures.open(HERE, pass).await;
        assert_eq!((r.status, r.code().as_str()), (403, "NO_PASSWORD"));
    }
}
