//! Password, sign-in, sign-out, the token and the gate in front of `/api/*`, over real HTTP with
//! a clock the tests move.

mod common;

use common::{JSON, Resp, START, TestCore, files_under, raw};

const PASSWORD: &str = "pw-Kq7!zR2w";
const MONTH: i64 = 30 * 24 * 60 * 60;

fn login_body(password: &str) -> String {
    serde_json::json!({ "password": password }).to_string()
}

fn login(c: &TestCore, password: &str) -> Resp {
    c.req(
        "POST",
        "/api/auth/login",
        &[JSON],
        Some(&login_body(password)),
    )
}

/// Signs in and returns `name=value` for the Cookie header.
fn sign_in(c: &TestCore) -> String {
    let r = login(c, PASSWORD);
    assert_eq!(r.status, 204, "{}", r.body);
    let set = r.header("set-cookie").unwrap();
    set.split(';').next().unwrap().to_string()
}

fn with_cookie(c: &TestCore, method: &str, path: &str, cookie: &str) -> Resp {
    let headers: Vec<(&str, &str)> = if method == "GET" {
        vec![("Cookie", cookie)]
    } else {
        vec![("Cookie", cookie), JSON]
    };
    c.req(method, path, &headers, (method != "GET").then_some("{}"))
}

fn session_row(c: &TestCore) -> Option<(i64, i64)> {
    c.db()
        .query_row(
            "SELECT expires_at, extended_at FROM login_sessions",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok()
}

fn signed_in(c: &TestCore, cookie: &str) -> bool {
    with_cookie(c, "GET", "/api/auth/state", cookie).json()["signedIn"]
        .as_bool()
        .unwrap()
}

#[test]
fn without_a_password_only_the_token_passes() {
    let c = TestCore::start(&[]);
    let bearer = c.bearer();
    let fake_cookie = format!("alweice_session_{}=abc", c.port);
    for (method, path, headers) in [
        ("GET", "/api/nonexistent", vec![]),
        ("GET", "/api/agents", vec![]),
        ("GET", "/api/agents", vec![("Cookie", fake_cookie.as_str())]),
        (
            "GET",
            "/api/agents",
            vec![("Authorization", "Bearer not-the-token")],
        ),
        ("POST", "/api/auth/logout", vec![JSON]),
        ("POST", "/api/agents", vec![JSON]),
    ] {
        let body = (method == "POST").then_some("{}");
        let r = c.req(method, path, &headers, body);
        assert_eq!(r.status, 403, "{method} {path} {headers:?}");
        assert_eq!(r.code(), "NO_PASSWORD");
        assert_eq!(
            r.json()["error"]["message"],
            "Set a password first: run alweice-hub password set in a terminal."
        );
    }
    let r = login(&c, "anything at all");
    assert_eq!(r.status, 403);
    assert_eq!(r.code(), "NO_PASSWORD");
    let r = c.get("/api/auth/state");
    assert_eq!(r.json()["passwordSet"], false);

    // The CLI's token works as usual.
    let auth = [("Authorization", bearer.as_str())];
    let r = c.req("GET", "/api/nonexistent", &auth, None);
    assert_eq!(r.status, 404);
    let r = c.req("GET", "/api/agents", &auth, None);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(
        r.json(),
        serde_json::json!({ "agents": [], "defaultAgentId": null })
    );
    let r = c.req("POST", "/api/auth/logout", &[auth[0], JSON], Some("{}"));
    assert_eq!(r.status, 204);
}

#[test]
fn wrong_password_is_401() {
    let c = TestCore::start(&[]);
    c.set_password(PASSWORD);
    let r = login(&c, "not the password");
    assert_eq!(r.status, 401);
    assert_eq!(r.code(), "WRONG_PASSWORD");
    assert_eq!(r.json()["error"]["message"], "Wrong password.");
    assert!(r.header("set-cookie").is_none());
}

#[test]
fn sign_in_sets_the_cookie_and_passes_the_gate() {
    let c = TestCore::start(&[]);
    c.set_password(PASSWORD);
    let r = login(&c, PASSWORD);
    assert_eq!(r.status, 204);
    let set = r.header("set-cookie").unwrap().to_string();
    let name = format!("alweice_session_{}=", c.port);
    assert!(set.starts_with(&name), "{set}");
    for part in ["HttpOnly", "SameSite=Strict", "Path=/", "Max-Age=2592000"] {
        assert!(set.split("; ").any(|p| p == part), "{part} missing: {set}");
    }
    assert!(!set.contains("Secure"));
    let value = set.split(';').next().unwrap().strip_prefix(&name).unwrap();
    assert_eq!(value.len(), 43, "32 bytes in base64url");
    let cookie = format!("{name}{value}");

    // Passes the gate: an unknown path is then 404.
    let r = with_cookie(&c, "GET", "/api/nonexistent", &cookie);
    assert_eq!(r.status, 404);
    assert_eq!(r.code(), "NOT_FOUND");
    let r = c.get("/api/nonexistent");
    assert_eq!(r.status, 401);
    assert_eq!(r.code(), "UNAUTHORIZED");
    assert_eq!(r.json()["error"]["message"], "Sign in first.");
    assert!(signed_in(&c, &cookie));
    assert!(!signed_in(&c, &format!("{name}someoneelse")));

    // Only the hash of the ID is stored.
    let stored: String = c
        .db()
        .query_row("SELECT id_hash FROM login_sessions", [], |r| r.get(0))
        .unwrap();
    assert_eq!(stored.len(), 64);
    assert_ne!(stored, value);
}

#[test]
fn a_cookie_for_another_port_does_not_count() {
    let c = TestCore::start(&[]);
    c.set_password(PASSWORD);
    let cookie = sign_in(&c);
    let value = cookie.split_once('=').unwrap().1;
    let other = format!("alweice_session_{}={value}", c.port + 1);
    assert_eq!(
        with_cookie(&c, "GET", "/api/nonexistent", &other).status,
        401
    );
}

#[test]
fn sign_out_ends_the_cookie() {
    let c = TestCore::start(&[]);
    c.set_password(PASSWORD);
    let cookie = sign_in(&c);
    let r = with_cookie(&c, "POST", "/api/auth/logout", &cookie);
    assert_eq!(r.status, 204);
    let cleared = r.header("set-cookie").unwrap();
    assert!(cleared.contains("Max-Age=0"), "{cleared}");
    assert_eq!(session_row(&c), None);
    let r = with_cookie(&c, "GET", "/api/nonexistent", &cookie);
    assert_eq!(r.status, 401);
    assert!(!signed_in(&c, &cookie));
}

#[test]
fn setting_the_password_while_running_ends_sign_ins() {
    let c = TestCore::start(&[]);
    c.set_password(PASSWORD);
    let cookie = sign_in(&c);
    assert_eq!(
        with_cookie(&c, "GET", "/api/nonexistent", &cookie).status,
        404
    );
    // What `password set` does, on its own connection, while the core runs.
    c.set_password("another password");
    let r = with_cookie(&c, "GET", "/api/nonexistent", &cookie);
    assert_eq!(r.status, 401);
    assert_eq!(r.code(), "UNAUTHORIZED");
    assert_eq!(login(&c, PASSWORD).status, 401);
    assert_eq!(login(&c, "another password").status, 204);
}

#[test]
fn use_extends_the_sign_in_at_most_once_a_minute() {
    let c = TestCore::start(&[]);
    c.set_password(PASSWORD);
    let cookie = sign_in(&c);
    assert_eq!(session_row(&c), Some((START + MONTH, START)));

    c.clock.advance(60 - 1);
    let r = with_cookie(&c, "GET", "/api/nonexistent", &cookie);
    assert_eq!(r.status, 404);
    assert!(r.header("set-cookie").is_none());
    assert_eq!(session_row(&c), Some((START + MONTH, START)));

    c.clock.advance(2); // 61 s after the sign-in
    let now = START + 61;
    let r = with_cookie(&c, "GET", "/api/nonexistent", &cookie);
    assert_eq!(r.status, 404);
    let set = r.header("set-cookie").unwrap();
    assert!(set.starts_with(&format!("{cookie};")), "{set}");
    assert!(set.contains("Max-Age=2592000"), "{set}");
    assert_eq!(session_row(&c), Some((now + MONTH, now)));

    // The state endpoint counts as use too.
    c.clock.advance(61);
    let r = with_cookie(&c, "GET", "/api/auth/state", &cookie);
    assert!(r.header("set-cookie").is_some());
    assert_eq!(session_row(&c), Some((now + 61 + MONTH, now + 61)));
}

#[test]
fn an_expired_sign_in_is_401_and_cleaned_up() {
    let c = TestCore::start(&[]);
    c.set_password(PASSWORD);
    let cookie = sign_in(&c);
    c.db()
        .execute("UPDATE login_sessions SET expires_at = ?1", [START - 1])
        .unwrap();
    assert_eq!(
        with_cookie(&c, "GET", "/api/nonexistent", &cookie).status,
        401
    );
    assert_eq!(session_row(&c), None);
}

#[test]
fn thirty_days_without_use_signs_out() {
    let c = TestCore::start(&[]);
    c.set_password(PASSWORD);
    let cookie = sign_in(&c);
    c.clock.advance(MONTH - 1);
    assert!(signed_in(&c, &cookie)); // and that use extends it
    c.clock.advance(MONTH);
    assert!(!signed_in(&c, &cookie));
}

#[test]
fn signing_in_removes_expired_sign_ins() {
    let c = TestCore::start(&[]);
    c.set_password(PASSWORD);
    c.db()
        .execute(
            "INSERT INTO login_sessions (id_hash, expires_at, extended_at) VALUES ('old', ?1, 0)",
            [START],
        )
        .unwrap();
    sign_in(&c);
    let ids: Vec<String> = c
        .db()
        .prepare("SELECT id_hash FROM login_sessions")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(ids.len(), 1);
    assert_ne!(ids[0], "old");
}

#[test]
fn five_wrong_passwords_lock_sign_in_for_a_minute() {
    let c = TestCore::start(&[]);
    c.set_password(PASSWORD);
    let port = c.port;
    let body = login_body("wrong password");
    let threads: Vec<_> = (0..20)
        .map(|_| {
            let body = body.clone();
            std::thread::spawn(move || {
                common::req(port, "POST", "/api/auth/login", &[JSON], Some(&body))
            })
        })
        .collect();
    let mut statuses: Vec<u16> = threads
        .into_iter()
        .map(|t| t.join().unwrap().status)
        .collect();
    statuses.sort();
    // Only five were compared; the rest were refused without comparing.
    assert_eq!(
        statuses.iter().filter(|s| **s == 401).count(),
        5,
        "{statuses:?}"
    );
    assert_eq!(
        statuses.iter().filter(|s| **s == 429).count(),
        15,
        "{statuses:?}"
    );

    let r = login(&c, PASSWORD);
    assert_eq!(r.status, 429);
    assert_eq!(r.code(), "TOO_MANY_ATTEMPTS");
    assert_eq!(
        r.json()["error"]["message"],
        "Too many attempts. Try again in a minute."
    );
    c.clock.advance(59);
    assert_eq!(login(&c, PASSWORD).status, 429);
    c.clock.advance(1);
    assert_eq!(login(&c, PASSWORD).status, 204);
}

#[test]
fn a_success_resets_the_count() {
    let c = TestCore::start(&[]);
    c.set_password(PASSWORD);
    for _ in 0..4 {
        assert_eq!(login(&c, "wrong password").status, 401);
    }
    assert_eq!(login(&c, PASSWORD).status, 204);
    for _ in 0..4 {
        assert_eq!(login(&c, "wrong password").status, 401);
    }
    assert_eq!(login(&c, PASSWORD).status, 204);
}

#[test]
fn the_token_passes_the_gate() {
    let c = TestCore::start(&[]);
    c.set_password(PASSWORD);
    let bearer = c.bearer();
    let r = c.req(
        "GET",
        "/api/nonexistent",
        &[("Authorization", &bearer)],
        None,
    );
    assert_eq!(r.status, 404);
    for wrong in ["Bearer nope", "Bearer ", "Basic abc"] {
        let r = c.req("GET", "/api/nonexistent", &[("Authorization", wrong)], None);
        assert_eq!(r.status, 401, "{wrong}");
    }
    // signedIn looks at the cookie only.
    let r = c.req(
        "GET",
        "/api/auth/state",
        &[("Authorization", &bearer)],
        None,
    );
    assert_eq!(r.json()["signedIn"], false);
}

#[test]
fn logout_with_the_token_does_nothing() {
    let c = TestCore::start(&[]);
    c.set_password(PASSWORD);
    let cookie = sign_in(&c);
    let bearer = c.bearer();
    let r = c.req(
        "POST",
        "/api/auth/logout",
        &[("Authorization", &bearer), JSON],
        Some("{}"),
    );
    assert_eq!(r.status, 204);
    assert!(r.header("set-cookie").is_none());
    assert!(signed_in(&c, &cookie));
}

#[test]
fn bad_login_bodies_are_400() {
    let c = TestCore::start(&[]);
    c.set_password(PASSWORD);
    for body in [
        "not json".to_string(),
        "{}".to_string(),
        r#"{"password": 5}"#.to_string(),
        login_body(&"a".repeat(1025)),
    ] {
        let r = c.req("POST", "/api/auth/login", &[JSON], Some(&body));
        assert_eq!(r.status, 400, "{body:.40}");
        assert_eq!(r.code(), "BAD_REQUEST");
    }
    // 1024 characters is allowed (and wrong).
    assert_eq!(login(&c, &"密".repeat(1024)).status, 401);
}

#[test]
fn a_chunked_body_over_64_kib_is_413() {
    let c = TestCore::start(&[]);
    c.set_password(PASSWORD);
    let chunk = "x".repeat(16 * 1024);
    let mut request = format!(
        "POST /api/auth/login HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
        c.port
    );
    for _ in 0..5 {
        request.push_str(&format!("{:x}\r\n{chunk}\r\n", chunk.len()));
    }
    request.push_str("0\r\n\r\n");
    let r = raw(c.port, request.as_bytes());
    assert_eq!(r.status, 413, "{}", r.body);
    assert_eq!(r.code(), "PAYLOAD_TOO_LARGE");
}

#[test]
fn the_password_is_nowhere_in_the_data_folder() {
    let c = TestCore::start(&[]);
    c.set_password(PASSWORD);
    assert_eq!(login(&c, "wrong password").status, 401);
    let cookie = sign_in(&c);
    with_cookie(&c, "POST", "/api/auth/logout", &cookie);
    let value = cookie.split_once('=').unwrap().1.to_string();
    let files = files_under(&c.data_dir());
    assert!(!files.is_empty());
    for f in files {
        let bytes = std::fs::read(&f).unwrap();
        for secret in [PASSWORD, value.as_str(), c.token.as_str()] {
            assert!(
                !bytes.windows(secret.len()).any(|w| w == secret.as_bytes()),
                "{} holds a secret",
                f.display()
            );
        }
    }
}

#[test]
fn a_dead_cookie_is_cleared() {
    let c = TestCore::start(&[]);
    c.set_password(PASSWORD);
    let cookie = sign_in(&c);
    with_cookie(&c, "POST", "/api/auth/logout", &cookie);
    let r = with_cookie(&c, "GET", "/api/nonexistent", &cookie);
    assert_eq!(r.status, 401);
    assert!(r.header("set-cookie").unwrap().contains("Max-Age=0"));
    // Without a cookie there is nothing to clear.
    assert!(c.get("/api/nonexistent").header("set-cookie").is_none());
}

#[test]
fn signing_in_again_replaces_the_browser_s_sign_in() {
    let c = TestCore::start(&[]);
    c.set_password(PASSWORD);
    let old = sign_in(&c);
    let r = c.req(
        "POST",
        "/api/auth/login",
        &[JSON, ("Cookie", &old)],
        Some(&login_body(PASSWORD)),
    );
    assert_eq!(r.status, 204);
    let new = r
        .header("set-cookie")
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();
    assert_ne!(new, old);
    assert_eq!(with_cookie(&c, "GET", "/api/nonexistent", &old).status, 401);
    assert_eq!(with_cookie(&c, "GET", "/api/nonexistent", &new).status, 404);
    let rows: i64 = c
        .db()
        .query_row("SELECT COUNT(*) FROM login_sessions", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 1);
}
