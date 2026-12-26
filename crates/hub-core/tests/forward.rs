//! `/api/machines/{id}/api/*` passed on to a remote hub (DESIGN-33 I4). The remote is another
//! core in this process (`connect_to`) or a fake one (`common::remote`); only the container
//! test goes through real SSH.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::sync::Arc;

use common::machines::{
    CONNECT_WITHIN, connect_route, connect_to, free_port, rig, route_to, state_events, states_of,
};
use common::remote::{Answer, FakeRemote, fake_remote, ok_remote};
use common::{JSON, TestCore};
use hub_core::machines::{MachineState, Reason, Route};
use hub_platform::testing::write_fake_cli;
use hub_ssh::testing::Account;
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
fn a_request_reaches_the_remote_hub() {
    let a = TestCore::start(&[]);
    let mut b = TestCore::start(&[]);
    b.version = Some("9.9.9-remote".into());
    b.restart();
    connect_to(&a, "m1", &b);

    let r = get(&a, "/api/machines/m1/api/hub");
    assert_eq!(r.status, 200, "{}", r.body);
    // Both cores run in this process, so `pid` is the same: the version tells them apart.
    assert_eq!(r.json()["version"], "9.9.9-remote");
    assert_ne!(get(&a, "/api/hub").json()["version"], "9.9.9-remote");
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
fn this_cores_sign_in_comes_first() {
    let a = TestCore::start(&[]);
    let b = TestCore::start(&[]);
    connect_to(&a, "m1", &b);
    let r = a.get("/api/machines/m1/api/hub");
    assert_eq!((r.status, r.code().as_str()), (403, "NO_PASSWORD"));
    a.set_password(common::live::PASSWORD);
    let r = a.get("/api/machines/m1/api/hub");
    assert_eq!((r.status, r.code().as_str()), (401, "UNAUTHORIZED"));
    // A browser signed in here is let through, and its cookie does not go on.
    let cookie = common::sign_in(&a);
    let r = a.req(
        "GET",
        "/api/machines/m1/api/hub",
        &[("Cookie", &cookie)],
        None,
    );
    assert_eq!(r.status, 200, "{}", r.body);
}

#[test]
fn what_goes_out_is_the_remotes_sign_in_not_this_ones() {
    let a = TestCore::start(&[]);
    a.set_password(common::live::PASSWORD);
    let cookie = common::sign_in(&a);
    let remote = ok_remote(&a);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    let origin = common::origin(&a);
    let referer = format!("{origin}/chat");
    let r = a.req(
        "GET",
        "/api/machines/m1/api/hub?x=1",
        &[
            ("Cookie", &cookie),
            ("Authorization", &a.bearer()),
            ("Origin", &origin),
            ("Referer", &referer),
            ("Connection", "x-foo"),
            ("X-Foo", "1"),
            ("X-Bar", "2"),
        ],
        None,
    );
    assert_eq!(r.status, 200, "{}", r.body);
    let seen = remote.seen_at("/api/hub");
    assert_eq!(seen.len(), 1, "{seen:?}");
    let seen = &seen[0];
    assert_eq!(seen.method, "GET");
    assert_eq!(seen.query.as_deref(), Some("x=1"));
    for gone in ["cookie", "origin", "referer", "x-foo"] {
        assert_eq!(seen.header(gone), None, "{gone}: {:?}", seen.headers);
    }
    assert_eq!(seen.header("x-bar"), Some("2"));
    assert_eq!(
        seen.header("authorization"),
        Some(format!("Bearer {}", remote.token).as_str())
    );
    assert_eq!(
        seen.header("host"),
        Some(format!("127.0.0.1:{}", remote.port).as_str())
    );
}

#[test]
fn what_comes_back_has_no_cookie_and_no_hop_by_hop() {
    let a = TestCore::start(&[]);
    let remote = fake_remote(
        &a,
        Arc::new(|_, _| Answer {
            status: 200,
            headers: vec![
                ("set-cookie", "remote=1; Path=/".into()),
                ("keep-alive", "timeout=5".into()),
                (
                    "content-security-policy",
                    "default-src 'none'; img-src data:".into(),
                ),
                ("cache-control", "no-store".into()),
                ("content-type", "text/plain; charset=utf-8".into()),
                ("x-remote", "yes".into()),
            ],
            body: "hello".into(),
        }),
    );
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    let r = get(&a, "/api/machines/m1/api/anything");
    assert_eq!(r.status, 200);
    assert_eq!(r.body, "hello");
    assert_eq!(r.header("set-cookie"), None, "{:?}", r.headers);
    assert_eq!(r.header("keep-alive"), None, "{:?}", r.headers);
    assert_eq!(r.all("content-security-policy"), [OPAQUE]);
    assert_eq!(r.header("cache-control"), Some("no-store"));
    assert_eq!(r.header("content-type"), Some("text/plain; charset=utf-8"));
    assert_eq!(r.header("x-remote"), Some("yes"));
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
fn a_machine_not_on_the_list_is_404() {
    let a = TestCore::start(&[]);
    let r = get(&a, "/api/machines/nope/api/hub");
    assert_eq!((r.status, r.code().as_str()), (404, "MACHINE_NOT_FOUND"));
}

/// Through real SSH: the container's core answers. Linux only (it needs a Linux
/// `alweice-hub` for the container).
#[test]
fn a_request_reaches_the_containers_hub_over_ssh() {
    let Some(mut r) = rig(true) else {
        return;
    };
    r.add_container("box");
    r.c.restart();
    r.wait_state("box", MachineState::Connected, CONNECT_WITHIN);
    let resp = get(&r.c, "/api/machines/box/api/hub");
    assert_eq!(resp.status, 200, "{}", resp.body);
    let status = r.sshd.hub_status(Account::Key);
    assert_eq!(resp.json()["pid"], status["pid"], "{status}");
    assert_ne!(resp.json()["pid"], json!(std::process::id()));
}

/// Answers `/api/hub` with `first` the first time and `then` after; everything else `200 {}`.
fn remote_answering(
    c: &TestCore,
    first: (u16, &'static str),
    then: (u16, &'static str),
) -> FakeRemote {
    fake_remote(
        c,
        Arc::new(move |seen, before| {
            if seen.path != "/api/hub" {
                return Answer::json(200, "{}");
            }
            let (status, body) = if before == 0 { first } else { then };
            Answer::json(status, body)
        }),
    )
}

const UNAUTHORIZED: (u16, &str) = (
    401,
    r#"{"error":{"code":"UNAUTHORIZED","message":"Sign in first."}}"#,
);
const NO_PASSWORD: (u16, &str) = (
    403,
    r#"{"error":{"code":"NO_PASSWORD","message":"Set a password first."}}"#,
);
const LOCKED: (u16, &str) = (
    423,
    r#"{"error":{"code":"LOCKED","message":"The Hub is locked."}}"#,
);
const BROWSER_ONLY: (u16, &str) = (
    403,
    r#"{"error":{"code":"BROWSER_ONLY","message":"Browser only."}}"#,
);
const HUB: (u16, &str) = (200, r#"{"api":2,"version":"x","pid":1}"#);

#[test]
fn a_new_remote_token_is_read_and_the_request_sent_again() {
    let a = TestCore::start(&[]);
    let remote = remote_answering(&a, UNAUTHORIZED, HUB);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    a.machines()
        .set_token_for_test(&"m1".to_string(), "new-token");
    let r = a.req(
        "POST",
        "/api/machines/m1/api/hub",
        &[("Authorization", &a.bearer()), JSON],
        Some(r#"{"same":"body"}"#),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["pid"], 1);
    assert_eq!(r.header("set-cookie"), None);
    let seen = remote.seen_at("/api/hub");
    assert_eq!(seen.len(), 2, "{seen:?}");
    assert_eq!(seen[0].body, r#"{"same":"body"}"#);
    assert_eq!(seen[1].body, seen[0].body);
    assert_eq!(seen[1].header("authorization"), Some("Bearer new-token"));
    assert_eq!(
        a.machines().get(&"m1".to_string()).unwrap().state,
        MachineState::Connected
    );
}

fn goes_offline_on(answer: (u16, &'static str), with_new_token: bool) {
    let a = TestCore::start(&[]);
    let remote = remote_answering(&a, answer, answer);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    if with_new_token {
        a.machines()
            .set_token_for_test(&"m1".to_string(), "new-token");
    }
    let r = get(&a, "/api/machines/m1/api/hub");
    assert_eq!(
        (r.status, r.code().as_str()),
        (503, "MACHINE_OFFLINE"),
        "{answer:?}"
    );
    let tries = if with_new_token { 2 } else { 1 };
    assert_eq!(remote.seen_at("/api/hub").len(), tries, "{answer:?}");
    let view = a.machines().get(&"m1".to_string()).unwrap();
    assert_eq!(
        (view.state, view.reason),
        (MachineState::Offline, Some(Reason::HubMissing))
    );
    let events = state_events(&a, |events| {
        states_of(events, "m1").last() == Some(&"offline")
    });
    let offline = events.last().unwrap();
    assert_eq!(offline["data"]["reason"], "hub_missing", "{events:?}");
}

#[test]
fn a_remote_that_keeps_refusing_takes_the_machine_offline() {
    for answer in [UNAUTHORIZED, NO_PASSWORD, LOCKED] {
        goes_offline_on(answer, true);
        goes_offline_on(answer, false);
    }
}

#[test]
fn another_403_comes_back_as_it_is() {
    let a = TestCore::start(&[]);
    let remote = remote_answering(&a, BROWSER_ONLY, HUB);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    a.machines()
        .set_token_for_test(&"m1".to_string(), "new-token");
    let r = get(&a, "/api/machines/m1/api/hub");
    assert_eq!((r.status, r.code().as_str()), (403, "BROWSER_ONLY"));
    assert_eq!(remote.seen_at("/api/hub").len(), 1);
    assert_eq!(
        a.machines().get(&"m1".to_string()).unwrap().state,
        MachineState::Connected
    );
}

fn set_cache(c: &TestCore, id: &str, cache: Option<&str>) {
    c.db()
        .execute(
            "UPDATE machines SET sessions_cache = ?1 WHERE id = ?2",
            rusqlite::params![cache, id],
        )
        .unwrap();
}

const CACHE: &str = r#"{"sessions":[{"id":"01JREMOTE","title":"Cached"}],"seq":42,"run":"01JRUN"}"#;

#[test]
fn an_offline_machine_answers_its_list_from_the_cache() {
    let a = TestCore::start(&[]);
    let b = TestCore::start(&[]);
    connect_to(&a, "m1", &b);
    a.rt.block_on(
        a.machines()
            .disconnect(&"m1".to_string(), Reason::Disconnected),
    );
    set_cache(&a, "m1", Some(CACHE));

    let r = get(&a, "/api/machines/m1/api/sessions");
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(
        r.json(),
        json!({"sessions":[{"id":"01JREMOTE","title":"Cached"}],"seq":0,"run":"","offline":true})
    );
    let r = get(&a, "/api/machines/m1/api/agents");
    assert_eq!((r.status, r.code().as_str()), (503, "MACHINE_OFFLINE"));
    let r = get(&a, "/api/machines/m1/api/sessions/01JREMOTE");
    assert_eq!((r.status, r.code().as_str()), (503, "MACHINE_OFFLINE"));

    set_cache(&a, "m1", None);
    let r = get(&a, "/api/machines/m1/api/sessions");
    assert_eq!(
        r.json(),
        json!({"sessions":[],"seq":0,"run":"","offline":true})
    );
    set_cache(&a, "m1", Some("not json"));
    let r = get(&a, "/api/machines/m1/api/sessions");
    assert_eq!(
        r.json(),
        json!({"sessions":[],"seq":0,"run":"","offline":true})
    );
}

#[test]
fn an_incompatible_machine_answers_its_list_from_the_cache() {
    let a = TestCore::start(&[]);
    connect_route(&a, "m1", Route::Incompatible);
    set_cache(&a, "m1", Some(CACHE));
    let r = get(&a, "/api/machines/m1/api/sessions");
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(
        r.json(),
        json!({"sessions":[{"id":"01JREMOTE","title":"Cached"}],"seq":0,"run":"","incompatible":true})
    );
    let r = post(&a, "/api/machines/m1/api/sessions", "{}");
    assert_eq!((r.status, r.code().as_str()), (409, "MACHINE_INCOMPATIBLE"));
}

#[test]
fn a_forward_nobody_listens_on_is_424() {
    let a = TestCore::start(&[]);
    connect_route(&a, "m1", route_to(free_port(), "t"));
    let r = get(&a, "/api/machines/m1/api/hub");
    assert_eq!((r.status, r.code().as_str()), (424, "MACHINE_UNREACHABLE"));
    // Not this request's to decide: the forward's watcher does.
    assert_eq!(
        a.machines().get(&"m1".to_string()).unwrap().state,
        MachineState::Connected
    );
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
