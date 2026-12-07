//! Request checks, response headers and web files, over real HTTP.

mod common;

use common::{JSON, TestCore, raw};

const INDEX: &str = "<!doctype html><div id=\"app\"></div>";

fn core() -> TestCore {
    TestCore::start(&[("index.html", INDEX), ("assets/app.js", "console.log(1)")])
}

#[test]
fn auth_state_without_password() {
    let c = core();
    let r = c.get("/api/auth/state");
    assert_eq!(r.status, 200);
    assert_eq!(
        r.json(),
        serde_json::json!({"api": 1, "passwordSet": false, "signedIn": false})
    );
    assert!(
        r.header("content-type")
            .unwrap()
            .starts_with("application/json")
    );
}

#[test]
fn foreign_host_is_421() {
    let c = core();
    let host = format!("evil.example:{}", c.port);
    let r = c.req("GET", "/api/auth/state", &[("Host", &host)], None);
    assert_eq!(r.status, 421);
    assert_eq!(r.code(), "BAD_HOST");
    assert_eq!(r.json()["error"]["message"], "Unknown host.");
    // Web files too.
    assert_eq!(c.req("GET", "/", &[("Host", &host)], None).status, 421);
}

#[test]
fn wrong_port_in_host_is_421() {
    let c = core();
    let host = format!("127.0.0.1:{}", c.port + 1);
    assert_eq!(c.req("GET", "/", &[("Host", &host)], None).status, 421);
}

#[test]
fn localhost_host_is_accepted_in_any_case() {
    let c = core();
    let host = format!("LocalHost:{}", c.port);
    assert_eq!(
        c.req("GET", "/api/auth/state", &[("Host", &host)], None)
            .status,
        200
    );
}

#[test]
fn missing_host_is_421() {
    let c = core();
    // HTTP/1.0 allows a request without Host.
    let r = raw(c.port, b"GET /api/auth/state HTTP/1.0\r\n\r\n");
    assert_eq!(r.status, 421);
    assert_eq!(r.code(), "BAD_HOST");
}

#[test]
fn foreign_origin_is_403() {
    let c = core();
    let r = c.req(
        "POST",
        "/api/anything",
        &[("Origin", "http://evil.example"), JSON],
        Some("{}"),
    );
    assert_eq!(r.status, 403);
    assert_eq!(r.code(), "CROSS_SITE");
    assert_eq!(r.json()["error"]["message"], "Cross-site request refused.");
}

#[test]
fn text_plain_is_415() {
    let c = core();
    let r = c.req(
        "POST",
        "/api/anything",
        &[("Content-Type", "text/plain")],
        Some("{}"),
    );
    assert_eq!(r.status, 415);
    assert_eq!(r.code(), "UNSUPPORTED_MEDIA_TYPE");
    assert_eq!(r.json()["error"]["message"], "Send JSON.");
}

#[test]
fn post_without_content_type_is_415() {
    let c = core();
    assert_eq!(c.req("POST", "/api/auth/logout", &[], None).status, 415);
    assert_eq!(c.req("DELETE", "/api/anything", &[], None).status, 415);
}

#[test]
fn json_with_charset_passes_the_checks() {
    let c = core();
    let origin = format!("http://127.0.0.1:{}", c.port);
    let r = c.req(
        "POST",
        "/api/anything",
        &[
            ("Content-Type", "application/json; charset=utf-8"),
            ("Origin", &origin),
        ],
        Some("{}"),
    );
    // Past every check; the sign-in gate answers.
    assert_eq!(r.status, 403);
    assert_eq!(r.code(), "NO_PASSWORD");
}

#[test]
fn content_length_over_64_kib_is_413() {
    let c = core();
    let port = c.port;
    let body = "x".repeat(64 * 1024 + 1);
    let r = c.req("POST", "/api/anything", &[JSON], Some(&body));
    assert_eq!(r.status, 413, "{}", r.body);
    assert_eq!(r.code(), "PAYLOAD_TOO_LARGE");
    assert_eq!(r.json()["error"]["message"], "Request too large.");
    // Only announced: answered before the body arrives.
    let head = format!(
        "POST /api/anything HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: 10000000\r\nConnection: close\r\n\r\n"
    );
    assert_eq!(raw(port, head.as_bytes()).status, 413);
}

#[test]
fn options_is_405_without_cors() {
    let c = core();
    let origin = format!("http://127.0.0.1:{}", c.port);
    for path in ["/api/auth/logout", "/", "/agents"] {
        let r = c.req(
            "OPTIONS",
            path,
            &[
                ("Origin", "http://evil.example"),
                ("Access-Control-Request-Method", "POST"),
            ],
            None,
        );
        assert_eq!(r.status, 405, "{path}");
        assert!(r.header("access-control-allow-origin").is_none());
        let r = c.req("OPTIONS", path, &[("Origin", &origin)], None);
        assert_eq!(r.status, 405, "{path}");
    }
}

#[test]
fn every_response_has_the_csp() {
    let c = core();
    let csp = "default-src 'self'; frame-ancestors 'none'";
    let host = format!("evil.example:{}", c.port);
    for r in [
        c.get("/api/auth/state"),
        c.get("/"),
        c.get("/api/nope"),
        c.req("GET", "/", &[("Host", &host)], None),
        c.req("OPTIONS", "/", &[], None),
        c.req("POST", "/api/x", &[], None),
    ] {
        assert_eq!(r.all("content-security-policy"), vec![csp], "{}", r.status);
        assert!(r.header("access-control-allow-origin").is_none());
    }
}

#[test]
fn unknown_api_path_is_404_json() {
    let c = core();
    c.set_password("a test password");
    let bearer = c.bearer();
    let r = c.req("GET", "/api/nope", &[("Authorization", &bearer)], None);
    assert_eq!(r.status, 404);
    assert_eq!(r.code(), "NOT_FOUND");
    assert_eq!(r.json()["error"]["message"], "Not found.");
}

#[test]
fn wrong_method_on_a_route_is_405_json() {
    let c = core();
    let r = c.req("POST", "/api/auth/state", &[JSON], Some("{}"));
    assert_eq!(r.status, 405);
    assert_eq!(r.code(), "METHOD_NOT_ALLOWED");
}

#[test]
fn web_files_and_spa_fallback() {
    let c = core();
    let r = c.get("/");
    assert_eq!(r.status, 200);
    assert_eq!(r.body, INDEX);
    assert!(r.header("content-type").unwrap().starts_with("text/html"));
    let r = c.get("/agents");
    assert_eq!(r.status, 200);
    assert_eq!(r.body, INDEX);
    let r = c.get("/login?x=1");
    assert_eq!(r.body, INDEX);
    let r = c.get("/assets/app.js");
    assert_eq!(r.status, 200);
    assert_eq!(r.body, "console.log(1)");
    assert!(
        r.header("content-type")
            .unwrap()
            .starts_with("text/javascript")
    );
    let r = c.req("HEAD", "/agents", &[], None);
    assert_eq!(r.status, 200);
    assert_eq!(r.body, "");
}

#[test]
fn path_traversal_is_404() {
    let c = core();
    std::fs::write(c.dir.path().join("Cargo.toml"), "secret").unwrap();
    for path in [
        "/../Cargo.toml",
        "/assets/../../Cargo.toml",
        "/%2e%2e/Cargo.toml",
        "/..%2fCargo.toml",
        "/..%5cCargo.toml",
    ] {
        let r = c.get(path);
        assert_eq!(r.status, 404, "{path}");
        assert!(!r.body.contains("secret"));
    }
}

#[test]
fn post_to_a_web_path_is_405() {
    let c = core();
    assert_eq!(c.req("POST", "/agents", &[JSON], Some("{}")).status, 405);
}

#[test]
fn without_index_html_web_paths_are_404() {
    let c = TestCore::start(&[("other.txt", "x")]);
    assert_eq!(c.get("/").status, 404);
    assert_eq!(c.get("/agents").status, 404);
    assert_eq!(c.get("/other.txt").status, 404);
    assert_eq!(c.get("/api/auth/state").status, 200);
}
