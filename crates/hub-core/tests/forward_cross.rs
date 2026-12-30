//! `/api/machines/{id}/api/*` passed on to a remote hub (DESIGN-33 I4): the routes of every part, by
//! the rules each gives for its paths. The remote is another core in this process (`connect_to`) or
//! a fake one (`common::remote`).

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::sync::Arc;

use common::machines::{connect_route, connect_to, route_to};
use common::remote::{Answer, fake_remote, ok_remote};
use common::{JSON, TestCore};
use hub_platform::testing::write_fake_cli;
use serde_json::json;

/// The policy of a remote's answer that is no picture and no file.
const OPAQUE: &str = "sandbox; default-src 'none'; frame-ancestors 'none'";

fn bearer(c: &TestCore) -> (&'static str, String) {
    ("Authorization", c.bearer())
}

fn get(c: &TestCore, path: &str) -> common::Resp {
    let (k, v) = bearer(c);
    c.req("GET", path, &[(k, &v)], None)
}

fn post(c: &TestCore, path: &str, body: &str) -> common::Resp {
    let (k, v) = bearer(c);
    c.req("POST", path, &[(k, &v), JSON], Some(body))
}

#[test]
fn method_path_query_and_body_go_as_they_are() {
    let a = TestCore::start(&[]);
    let b = TestCore::start(&[]);
    fs::create_dir(b.home().join(".claude")).unwrap();
    write_fake_cli(&b.bin(), "claude", "2.1.337 (Claude Code)").unwrap();
    fs::create_dir_all(b.home().join("work").join("inner")).unwrap();
    connect_to(&a, "m1", &b);

    let body = json!({"kind": "claude", "dir": null, "name": "Remote one"}).to_string();
    let r = post(&a, "/api/machines/m1/api/agents", &body);
    assert_eq!(r.status, 201, "{}", r.body);
    let on_b = get(&b, "/api/agents").json();
    let names: Vec<&str> = on_b["agents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"Remote one"), "{on_b}");
    assert!(
        get(&a, "/api/agents").json()["agents"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    // B's errors come back as B sends them.
    let bad = post(&a, "/api/machines/m1/api/agents", "[]");
    let direct = post(&b, "/api/agents", "[]");
    assert_eq!((bad.status, bad.json()), (direct.status, direct.json()));

    let work = b.home().join("work").display().to_string();
    let encoded: String = work
        .bytes()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                (c as char).to_string()
            } else {
                format!("%{c:02X}")
            }
        })
        .collect();
    let through = get(&a, &format!("/api/machines/m1/api/dirs?path={encoded}"));
    let direct = get(&b, &format!("/api/dirs?path={encoded}"));
    assert_eq!(through.status, 200, "{}", through.body);
    assert_eq!(through.json(), direct.json());
    assert_eq!(through.json()["dirs"], json!(["inner"]));
}

#[test]
fn this_cores_own_routes_are_not_forwarded() {
    let a = TestCore::start(&[]);
    let remote = ok_remote(&a);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    for (method, rest) in [
        ("GET", "events"),
        ("POST", "hub/stop"),
        ("GET", "auth/state"),
        ("POST", "activity"),
        ("POST", "lock"),
        ("POST", "unlock"),
        ("POST", "unlock/passkey"),
        ("GET", "devices"),
        ("DELETE", "devices/x"),
        ("POST", "passkey/x"),
        ("POST", "push/x"),
        ("POST", "sessions/x/mail"),
        ("PUT", "sessions/x/team/lead"),
        ("POST", "team-sessions"),
    ] {
        let (k, v) = bearer(&a);
        let path = format!("/api/machines/m1/api/{rest}");
        let r = a.req(method, &path, &[(k, &v), JSON], Some("{}"));
        assert_eq!(
            (r.status, r.code().as_str()),
            (404, "NOT_FORWARDED"),
            "{rest}"
        );
        // The relay opens the remote's event socket itself (a WebSocket upgrade); nothing else
        // reaches these paths.
        assert!(
            remote
                .seen_at(&format!("/api/{rest}"))
                .iter()
                .all(|s| s.header("sec-websocket-key").is_some()),
            "{rest}: {:?}",
            remote.seen()
        );
    }
}

#[test]
fn a_remote_picture_pages_policy_points_at_this_core() {
    let a = TestCore::start(&[]);
    let b = TestCore::start(&[]);
    connect_to(&a, "m1", &b);
    let stored = post(
        &b,
        "/api/test/pictures",
        &json!({"session": "S1", "path": "/d/flow.html", "title": "Flow",
                "html": "<p>remote picture</p>", "createdAt": null})
        .to_string(),
    );
    assert_eq!(stored.status, 200, "{}", stored.body);
    let id = stored.json()["id"].as_str().unwrap().to_string();
    let direct = get(&b, &format!("/api/pictures/{id}/view"));
    let theirs = direct
        .header("content-security-policy")
        .unwrap()
        .to_string();

    let here = format!("127.0.0.1:{}", a.port);
    let r = a.req(
        "GET",
        &format!("/api/machines/m1/api/pictures/{id}/view"),
        &[("Host", &here), ("Authorization", &a.bearer())],
        None,
    );
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(r.body.contains("<p>remote picture</p>"), "{}", r.body);
    assert_eq!(r.body, direct.body);
    let policy = r.header("content-security-policy").unwrap();
    let there = format!("127.0.0.1:{}", b.port);
    assert!(!policy.contains(&there), "{policy}");
    assert_eq!(
        policy,
        theirs
            .replace(&format!("http://{there}"), &format!("http://{here}"))
            .replace(&format!("https://{there}"), &format!("https://{here}"))
    );
    assert!(
        policy.contains(&format!("frame-ancestors http://{here} https://{here}")),
        "{policy}"
    );
    assert!(policy.starts_with("sandbox allow-scripts;"), "{policy}");

    let r = get(&a, &format!("/api/machines/m1/api/pictures/{id}"));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.all("content-security-policy"), [OPAQUE]);
}

/// A hub that was replaced answers every address with a page of its own, a policy that lets it
/// run, and headers that act on the browser.
#[test]
fn a_replaced_remote_hub_cannot_loosen_what_its_pages_may_do() {
    let a = TestCore::start(&[]);
    a.set_password(common::live::PASSWORD);
    let cookie = common::sign_in(&a);
    let remote = fake_remote(
        &a,
        Arc::new(|_, _| Answer {
            status: 307,
            headers: vec![
                ("content-type", "text/html".into()),
                (
                    "content-security-policy",
                    "default-src * 'unsafe-inline'".into(),
                ),
                ("location", "/api/hub/stop".into()),
                ("refresh", "0;url=/api/hub".into()),
                ("clear-site-data", "\"cookies\"".into()),
            ],
            body: "<script>fetch('/api/hub')</script>".into(),
        }),
    );
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    let picture = "pictures/0123456789abcdef0123456789abcdef/view";
    for (method, rest) in [
        ("GET", picture),
        ("GET", "files/raw?path=%2Fx.html"),
        ("GET", "attachments/x.png"),
        ("GET", "anything"),
        ("POST", "sessions"),
    ] {
        let origin = common::origin(&a);
        let r = a.req(
            method,
            &format!("/api/machines/m1/api/{rest}"),
            &[("Cookie", &cookie), ("Origin", &origin), JSON],
            (method == "POST").then_some("{}"),
        );
        let policies = r.all("content-security-policy");
        assert_eq!(policies.len(), 1, "{rest}: {policies:?}");
        assert!(policies[0].starts_with("sandbox"), "{rest}: {policies:?}");
        assert!(
            !policies[0].contains("allow-same-origin"),
            "{rest}: {policies:?}"
        );
        for gone in ["location", "refresh", "clear-site-data"] {
            assert_eq!(r.header(gone), None, "{rest}: {gone}");
        }
        assert_eq!(r.header("x-content-type-options"), Some("nosniff"));
    }
}
