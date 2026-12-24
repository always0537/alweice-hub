//! `/api/plugins*` (PRD-53). Another machine is a fake (`common::remote`).

#![cfg(feature = "test-hooks")]

mod common;

use common::live::PASSWORD;
use common::machines::{browser, connect_route, route_to, with_token};
use common::remote::ok_remote;
use common::{JSON, Resp, TestCore, sign_in};
use hub_core::machines::{Reason, Route};

const JOBS: &str = "/api/plugins/jobs";
const VIA: (&str, &str) = ("X-Alweice-Via", "browser");

/// A core with a password, and the cookie of a browser signed in to it.
fn core() -> (TestCore, String) {
    let c = TestCore::start(&[]);
    c.set_password(PASSWORD);
    let cookie = sign_in(&c);
    (c, cookie)
}

fn assert_error(r: &Resp, status: u16, code: &str) {
    assert_eq!(r.status, status, "{}", r.body);
    assert_eq!(r.code(), code, "{}", r.body);
}

/// Every endpoint: method, path, body, and what a browser gets.
fn requests() -> Vec<(&'static str, &'static str, Option<&'static str>, u16)> {
    vec![("GET", JOBS, None, 200)]
}

#[test]
fn only_an_unlocked_browser() {
    let (c, cookie) = core();
    let bearer = c.bearer();
    let locked = sign_in(&c);
    let r = browser(&c, &locked, "POST", "/api/lock", Some("{}"));
    assert_eq!(r.status, 204, "{}", r.body);
    for (method, path, body, status) in requests() {
        let send = |auth: &[(&str, &str)]| {
            let mut headers = auth.to_vec();
            headers.push(JSON);
            c.req(method, path, &headers, body)
        };
        let token = ("Authorization", bearer.as_str());
        for (auth, status, code) in [
            (vec![], 401, "UNAUTHORIZED"),
            (vec![VIA], 401, "UNAUTHORIZED"),
            (vec![token], 403, "BROWSER_ONLY"),
            (vec![token, ("X-Alweice-Via", "evil")], 403, "BROWSER_ONLY"),
            (vec![token, VIA, VIA], 403, "BROWSER_ONLY"),
            (vec![("Cookie", locked.as_str())], 423, "LOCKED"),
        ] {
            assert_error(&send(&auth), status, code);
        }
        for auth in [vec![token, VIA], vec![("Cookie", cookie.as_str())]] {
            let r = send(&auth);
            assert_eq!(r.status, status, "{method} {path}: {}", r.body);
        }
    }
}

/// `path` of machine `m1`.
fn there(path: &str) -> String {
    path.replacen("/api/", "/api/machines/m1/api/", 1)
}

#[test]
fn another_machines_plugins() {
    let (a, cookie) = core();
    let remote = ok_remote(&a);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    let bearer = a.bearer();
    for path in [
        "/api/plugins",
        "/api/plugins/jobs",
        "/api/%70lugins",
        "/api/%70lugins/jobs",
        "/api/plugins%2Fjobs",
    ] {
        let r = with_token(&a, "GET", &there(path), None);
        assert_error(&r, 403, "BROWSER_ONLY");
    }
    for (method, path, body) in [
        ("GET", "/api/plugins", None),
        ("GET", "/api/plugins/jobs", None),
        ("POST", "/api/plugins/marketplaces", Some("{}")),
        ("POST", "/api/plugins/marketplaces/x/refresh", Some("{}")),
        ("DELETE", "/api/plugins/marketplaces/x", None),
    ] {
        let send = |auth: &[(&str, &str)]| {
            let mut headers = auth.to_vec();
            headers.push(JSON);
            a.req(method, &there(path), &headers, body)
        };
        let token = ("Authorization", bearer.as_str());
        for auth in [vec![token], vec![token, VIA]] {
            assert_error(&send(&auth), 403, "BROWSER_ONLY");
        }
        let seen = remote.seen();
        assert!(
            !seen.iter().any(|s| s.path == path && s.method == method),
            "{method} {path}"
        );
        let r = send(&[("Cookie", &cookie), ("X-Alweice-Via", "evil")]);
        assert_eq!(r.status, 200, "{method} {path}: {}", r.body);
        let mut seen = remote.seen_at(path);
        seen.retain(|s| s.method == method);
        assert_eq!(seen.len(), 1, "{method} {path}");
        let via: Vec<&str> = seen[0]
            .headers
            .iter()
            .filter(|(k, _)| k == "x-alweice-via")
            .map(|(_, v)| v.as_str())
            .collect();
        assert_eq!(via, ["browser"], "{method} {path}");
        assert_eq!(seen[0].header("cookie"), None);
    }
    // Only what the browser asked for: a path the token was refused at is not there twice.
    let asked = remote
        .seen()
        .iter()
        .filter(|s| s.path.contains("lugins"))
        .count();
    assert_eq!(asked, 5);
}

#[test]
fn a_machine_that_is_away() {
    let (a, cookie) = core();
    let remote = ok_remote(&a);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    a.rt.block_on(
        a.machines()
            .disconnect(&"m1".to_string(), Reason::Disconnected),
    );
    let path = there("/api/plugins");
    let r = browser(&a, &cookie, "GET", &path, None);
    assert_error(&r, 503, "MACHINE_OFFLINE");

    connect_route(&a, "m1", Route::Incompatible);
    let r = browser(&a, &cookie, "GET", &path, None);
    assert_error(&r, 409, "MACHINE_INCOMPATIBLE");
}
