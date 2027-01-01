mod common;

use common::{JSON, Resp, TestCore, files_under};

const PASSWORD: &str = "pw-Kq7!zR2w";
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

    let r = with_cookie(&c, "GET", "/api/nonexistent", &cookie);
    assert_eq!(r.status, 404);
    assert_eq!(r.code(), "NOT_FOUND");
    let r = c.get("/api/nonexistent");
    assert_eq!(r.status, 401);
    assert_eq!(r.code(), "UNAUTHORIZED");
    assert_eq!(r.json()["error"]["message"], "Sign in first.");
    assert!(signed_in(&c, &cookie));
    assert!(!signed_in(&c, &format!("{name}someoneelse")));

    let stored: String = c
        .db()
        .query_row("SELECT id_hash FROM login_sessions", [], |r| r.get(0))
        .unwrap();
    assert_eq!(stored.len(), 64);
    assert_ne!(stored, value);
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
