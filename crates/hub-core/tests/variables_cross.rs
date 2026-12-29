//! The agents' variables (PRD-68) on another machine, through the forward. The other tests of the
//! variables are in hub-sessions.

#![cfg(feature = "test-hooks")]

mod common;

use common::machines::{browser, connect_route, route_to};
use common::remote::ok_remote;
use common::{JSON, Resp, TestCore, sign_in};

const PATHS: [(&str, &str); 4] = [
    ("GET", "/api/variables"),
    ("PUT", "/api/variables"),
    ("POST", "/api/variables/value"),
    ("POST", "/api/variables/remove"),
];

/// A core with a password, and the cookie of a browser signed in to it.
fn core() -> (TestCore, String) {
    let c = TestCore::start(&[]);
    c.set_password(common::live::PASSWORD);
    let cookie = sign_in(&c);
    (c, cookie)
}

fn assert_error(r: &Resp, status: u16, code: &str) {
    assert_eq!(r.status, status, "{}", r.body);
    assert_eq!(r.code(), code, "{}", r.body);
}

#[test]
fn this_cores_token_never_gets_to_a_remotes_variables() {
    let (a, cookie) = core();
    let remote = ok_remote(&a);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    let bearer = ("Authorization", &*a.bearer());
    for (method, path) in PATHS {
        let url = format!("/api/machines/m1{path}");
        let body = (method != "GET").then_some("{}");
        for headers in [
            &[bearer, JSON][..],
            &[bearer, JSON, ("X-Alweice-Via", "browser")],
        ] {
            assert_error(&a.req(method, &url, headers, body), 403, "BROWSER_ONLY");
        }
        let encoded = url.replace("variables", "%76ariables");
        let r = a.req(method, &encoded, &[bearer, JSON], body);
        assert_error(&r, 403, "BROWSER_ONLY");
        assert_eq!(a.req(method, &url, &[JSON], body).status, 401);
    }
    let seen = |path: &str| remote.seen_at(path);
    assert!(PATHS.iter().all(|(_, path)| seen(path).is_empty()));

    let r = browser(&a, &cookie, "GET", "/api/machines/m1/api/variables", None);
    assert_eq!(r.status, 200, "{}", r.body);
    let seen = seen("/api/variables");
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].header("x-alweice-via"), Some("browser"));
}
