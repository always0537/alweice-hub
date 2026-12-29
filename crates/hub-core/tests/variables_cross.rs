//! The agents' variables (PRD-68) on another machine, through the forward. The other tests of the
//! variables are in hub-sessions.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::PathBuf;

use common::machines::{browser, connect_route, connect_to, route_to};
use common::remote::ok_remote;
use common::{JSON, Resp, TestCore, sign_in};
use serde_json::{Value, json};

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

/// Registers a Claude Code agent in a folder of the core's temporary home; its settings file.
fn agent(c: &TestCore, cookie: &str) -> PathBuf {
    let dir = c.home().join("work");
    fs::create_dir(&dir).unwrap();
    let body = json!({"kind": "claude", "dir": dir.to_string_lossy(), "name": "work"});
    let r = browser(c, cookie, "POST", "/api/agents", Some(&body.to_string()));
    assert_eq!(r.status, 201, "{}", r.body);
    dir.join("settings.json")
}

#[test]
fn a_browser_changes_another_cores_variables() {
    let (a, cookie) = core();
    let (b, b_cookie) = core();
    connect_to(&a, "m1", &b);
    let (here, there) = (agent(&a, &cookie), agent(&b, &b_cookie));
    let ask = |method: &str, path: &str, body: Value| {
        let url = format!("/api/machines/m1/api/variables{path}");
        let r = browser(&a, &cookie, method, &url, Some(&body.to_string()));
        assert_eq!(r.status, 200, "{}", r.body);
        r.json()
    };
    let list = |c: &TestCore, cookie: &str| {
        let r = browser(c, cookie, "GET", "/api/variables", None);
        r.json()["variables"].clone()
    };
    let x = json!({"name": "X", "agent": null});
    let set = json!({"set": [{"name": "X", "agent": null, "value": "x"}]});
    let answer = ask("PUT", "", set);
    let listed = json!([{"name": "X", "shared": true, "own": []}]);
    assert_eq!(answer["variables"], listed);
    assert_eq!(list(&b, &b_cookie), listed);
    assert_eq!(list(&a, &cookie), json!([]));
    let settings: Value = serde_json::from_slice(&fs::read(&there).unwrap()).unwrap();
    assert_eq!(settings, json!({"env": {"X": "x"}}));
    assert_eq!(ask("POST", "/value", x.clone()), json!({"value": "x"}));

    assert_eq!(ask("POST", "/remove", x)["failed"], json!([]));
    assert_eq!(list(&b, &b_cookie), json!([]));
    assert!(!fs::read_to_string(&there).unwrap().contains("\"X\""));
    assert!(!here.exists());
}
