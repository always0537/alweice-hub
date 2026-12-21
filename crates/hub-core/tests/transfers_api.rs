//! `/api/transfers` (PRD-39 I11, I12): planning, starting, listing, cancelling and clearing the
//! transfers of this machine's queue, and their events. A is this machine, signed in with a
//! cookie; B is another core in this process, A's machine `m1`.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::Path;

use common::live::PASSWORD;
use common::machines::{browser, connect_route, connect_to, route_to};
use common::remote::ok_remote;
use common::{JSON, Resp, TestCore, sign_in};
use serde_json::{Value, json};

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

const ID: &str = "01JF0000000000000000000000";

/// A core with the password set, so a browser can sign in.
fn core() -> TestCore {
    let c = TestCore::start(&[]);
    c.set_password(PASSWORD);
    c
}

/// Every route, with a body a browser could send.
fn routes(plan: &Value) -> Vec<(&'static str, String, Option<String>)> {
    vec![
        ("GET", "/api/transfers".into(), None),
        (
            "POST",
            "/api/transfers".into(),
            Some(json!({"plan": ID}).to_string()),
        ),
        ("POST", "/api/transfers/plan".into(), Some(plan.to_string())),
        ("POST", "/api/transfers/clear".into(), Some("{}".into())),
        (
            "POST",
            format!("/api/transfers/{ID}/cancel"),
            Some("{}".into()),
        ),
        ("GET", format!("/api/transfers/{ID}/results"), None),
    ]
}

fn with(
    c: &TestCore,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> Resp {
    let mut all = headers.to_vec();
    if method != "GET" {
        all.push(JSON);
    }
    c.req(method, path, &all, body)
}

// ---- V15 ----

#[test]
fn only_a_signed_in_browser_may_use_the_transfers() {
    let a = core();
    let b = TestCore::start(&[]);
    connect_to(&a, "m1", &b);
    let src = a.home().join("data");
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("a.txt"), "a").unwrap();
    let dest = b.home().join("in");
    fs::create_dir_all(&dest).unwrap();
    let plan = json!({"op": "move", "from": "local", "paths": [s(&src)], "to": "m1",
                      "dest": s(&dest)});
    let bearer = a.bearer();
    for (method, path, body) in routes(&plan) {
        let token = [("Authorization", bearer.as_str())];
        let r = with(&a, method, &path, &token, body.as_deref());
        assert_eq!(
            (r.status, r.code().as_str()),
            (403, "BROWSER_ONLY"),
            "{path}"
        );
        // What another hub's forwarding adds for a browser is taken from a token's holder too.
        let forwarded = [
            ("Authorization", bearer.as_str()),
            ("x-alweice-via", "browser"),
        ];
        let r = with(&a, method, &path, &forwarded, body.as_deref());
        assert_eq!(
            (r.status, r.code().as_str()),
            (403, "BROWSER_ONLY"),
            "{path}"
        );
        let r = with(&a, method, &path, &[], body.as_deref());
        assert_eq!(r.status, 401, "{path}: {}", r.body);
    }
    let cookie = sign_in(&a);
    let r = browser(&a, &cookie, "GET", "/api/transfers", None);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["transfers"], json!([]));
    assert_eq!(r.header("cache-control"), Some("no-store"));
    assert!(src.join("a.txt").is_file());
    assert_eq!(fs::read_dir(&dest).unwrap().count(), 0);
}

#[test]
fn a_locked_browser_gets_423() {
    let a = core();
    let cookie = sign_in(&a);
    let r = browser(&a, &cookie, "POST", "/api/lock", Some("{}"));
    assert_eq!(r.status, 204, "{}", r.body);
    let plan = json!({"op": "copy", "from": "local", "paths": ["/x"], "to": "m1", "dest": "/y"});
    for (method, path, body) in routes(&plan) {
        let r = browser(&a, &cookie, method, &path, body.as_deref());
        assert_eq!((r.status, r.code().as_str()), (423, "LOCKED"), "{path}");
    }
}

#[test]
fn the_transfers_are_never_forwarded() {
    let a = core();
    let remote = ok_remote(&a);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    let cookie = sign_in(&a);
    for (method, path) in [
        ("GET", "/api/machines/m1/api/transfers"),
        ("POST", "/api/machines/m1/api/transfers"),
        ("POST", "/api/machines/m1/api/transfers/plan"),
        ("POST", "/api/machines/m1/api/transfers/clear"),
        ("GET", "/api/machines/m1/api/transfers/x/results"),
    ] {
        let r = browser(
            &a,
            &cookie,
            method,
            path,
            (method == "POST").then_some("{}"),
        );
        assert_eq!(
            (r.status, r.code().as_str()),
            (404, "NOT_FORWARDED"),
            "{path}"
        );
    }
    // The relay opens the remote's event socket itself; nothing reaches the transfers.
    let seen = remote.seen();
    assert!(
        seen.iter().all(|r| !r.path.starts_with("/api/transfers")),
        "{:?}",
        seen.iter().map(|r| &r.path).collect::<Vec<_>>()
    );
}
