//! The whole server put together: every part's routes are there, behind the sign-in and the body
//! limits. Every Rust change runs these, so only short flows belong here.

mod common;

use common::live::{PASSWORD, assert_error};
use common::{JSON, TestCore, next, origin, sign_in, try_connect};
use hub_base::testing::browser;
use serde_json::json;

/// One route of each part.
const PARTS: &[(&str, &str)] = &[
    ("files", "/api/files/roots"),
    ("agents", "/api/agents"),
    ("plugins", "/api/plugins/jobs"),
    ("sessions", "/api/sessions"),
    ("machines", "/api/machines"),
    ("transfers", "/api/transfers"),
];

/// The body limit registered for every path in `registered_limits_answer_413`.
const REGISTERED: usize = 1024 * 1024;

/// A core with a password, and the cookie of a signed-in browser.
fn core() -> (TestCore, String) {
    let c = TestCore::start(&[]);
    c.set_password(PASSWORD);
    let cookie = sign_in(&c);
    (c, cookie)
}

#[test]
fn every_part_is_wired() {
    let (c, cookie) = core();
    for (part, path) in PARTS {
        let r = browser(&c, &cookie, "GET", path, None);
        assert_eq!(r.status, 200, "{part}: GET {path}: {}", r.body);
    }
}

#[test]
fn every_part_needs_sign_in() {
    let (c, _) = core();
    for (part, path) in PARTS {
        let r = c.get(path);
        assert_eq!(r.status, 401, "{part}: GET {path}: {}", r.body);
        assert_error(&r, 401, "UNAUTHORIZED", "Sign in first.");
    }
}

#[test]
fn registered_limits_answer_413() {
    let (c, cookie) = core();
    let (bearer, origin) = (c.bearer(), origin(&c));
    let token = [("Authorization", bearer.as_str()), JSON];
    let page = [("Cookie", cookie.as_str()), ("Origin", &origin), JSON];
    let over = (REGISTERED + 1).to_string();
    // More than the default limit: without its registration a path refuses this too.
    let between = json!({ "text": "a".repeat(100 * 1024) }).to_string();
    for (method, path, headers) in [
        ("POST", "/mcp", &token[..]),
        ("PUT", "/api/agents/x/prompt", &page),
        ("POST", "/api/sessions/x/mail", &token),
        ("POST", "/api/hub-requests/x", &token),
    ] {
        // Only declared: the core refuses it before it reads the body.
        let declared = [headers, &[("Content-Length", &over)]].concat();
        let r = c.req(method, path, &declared, None);
        assert_eq!(r.status, 413, "{method} {path}: {}", r.body);
        assert_error(&r, 413, "PAYLOAD_TOO_LARGE", "Request too large.");

        let r = c.req(method, path, headers, Some(&between));
        assert_ne!(r.status, 413, "{method} {path}, 100 KiB: {}", r.body);
    }
}

#[test]
fn unknown_paths_are_json_404() {
    let (c, cookie) = core();
    for path in ["/api/nope", "/api/agents/x/nope"] {
        let r = browser(&c, &cookie, "GET", path, None);
        assert_error(&r, 404, "NOT_FOUND", "Not found.");
    }
}

#[test]
fn the_event_socket_starts() {
    let (c, cookie) = core();
    let headers = [("Cookie", cookie.as_str()), ("Origin", &origin(&c))];
    let mut socket = try_connect(&c, "since=0", &headers).unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(next(&mut socket)["type"], "hello");
}
