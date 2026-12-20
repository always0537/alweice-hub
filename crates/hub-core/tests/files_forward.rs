//! `/api/machines/{id}/api/files/*` (PRD-37 I8): a remote machine's files, read only for a
//! browser signed in here, with the marker that tells the remote so. The remote is a fake
//! (`common::remote`) or another core in this process (`connect_to`).

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;

use common::machines::{connect_route, connect_to, route_to};
use common::remote::ok_remote;
use common::{JSON, Resp, TestCore, sign_in};
use hub_core::machines::Route;
use serde_json::json;

const VIA: (&str, &str) = ("X-Alweice-Via", "browser");

/// Every byte but letters and digits percent-encoded, for a query value.
fn encode(value: &str) -> String {
    value
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// A core with a password, and the cookie of a browser signed in to it.
fn core() -> (TestCore, String) {
    let c = TestCore::start(&[]);
    c.set_password(common::live::PASSWORD);
    let cookie = sign_in(&c);
    (c, cookie)
}

/// The routes that read files, as `(route, method, query, body)`.
fn reads() -> [(
    &'static str,
    &'static str,
    &'static str,
    Option<&'static str>,
); 4] {
    [
        ("list", "GET", "?path=%2Fx", None),
        ("stat", "POST", "", Some(r#"{"paths":["/x"]}"#)),
        ("content", "GET", "?path=%2Fx", None),
        ("raw", "GET", "?path=%2Fx", None),
    ]
}

fn send(c: &TestCore, method: &str, path: &str, auth: &[(&str, &str)], body: Option<&str>) -> Resp {
    let mut headers = auth.to_vec();
    if body.is_some() {
        headers.push(JSON);
    }
    c.req(method, path, &headers, body)
}

#[test]
fn this_cores_token_never_reads_a_remote_machines_files() {
    let (a, _) = core();
    let remote = ok_remote(&a);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    let bearer = a.bearer();
    for (route, method, query, body) in reads() {
        let path = format!("/api/machines/m1/api/files/{route}{query}");
        for auth in [
            vec![("Authorization", bearer.as_str())],
            vec![("Authorization", bearer.as_str()), VIA],
        ] {
            let r = send(&a, method, &path, &auth, body);
            assert_eq!(r.status, 403, "{route} {auth:?}: {}", r.body);
            assert_eq!(r.code(), "BROWSER_ONLY", "{route} {auth:?}");
        }
        assert!(
            remote.seen_at(&format!("/api/files/{route}")).is_empty(),
            "{route}"
        );
    }
}

#[test]
fn a_browsers_read_goes_out_marked_with_the_remote_token() {
    let (a, cookie) = core();
    let remote = ok_remote(&a);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    for (route, method, query, body) in reads() {
        let path = format!("/api/machines/m1/api/files/{route}{query}");
        let r = send(&a, method, &path, &[("Cookie", &cookie)], body);
        assert_eq!(r.status, 200, "{route}: {}", r.body);
        let r = send(
            &a,
            method,
            &path,
            &[("Cookie", &cookie), ("X-Alweice-Via", "evil")],
            body,
        );
        assert_eq!(r.status, 200, "{route}: {}", r.body);
        let seen = remote.seen_at(&format!("/api/files/{route}"));
        assert_eq!(seen.len(), 2, "{route}");
        for s in seen {
            let via: Vec<&str> = s
                .headers
                .iter()
                .filter(|(k, _)| k == "x-alweice-via")
                .map(|(_, v)| v.as_str())
                .collect();
            assert_eq!(via, ["browser"], "{route}");
            let bearer = format!("Bearer {}", remote.token);
            assert_eq!(s.header("authorization"), Some(bearer.as_str()));
            assert_eq!(s.header("cookie"), None, "{route}");
            assert_eq!(s.method, method);
        }
    }
}

#[test]
fn other_forwarded_requests_carry_no_marker() {
    let (a, cookie) = core();
    let remote = ok_remote(&a);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    let bearer = a.bearer();
    for auth in [
        [("Cookie", cookie.as_str()), VIA],
        [("Authorization", bearer.as_str()), VIA],
    ] {
        let r = a.req("GET", "/api/machines/m1/api/hub", &auth, None);
        assert_eq!(r.status, 200, "{}", r.body);
    }
    let seen = remote.seen_at("/api/hub");
    assert_eq!(seen.len(), 2);
    for s in seen {
        assert_eq!(s.header("x-alweice-via"), None, "{:?}", s.headers);
    }
}

#[test]
fn an_offline_or_incompatible_machine_is_said_so() {
    let (a, cookie) = core();
    connect_route(&a, "off", Route::Offline);
    connect_route(&a, "old", Route::Incompatible);
    for (id, status, code) in [
        ("off", 503, "MACHINE_OFFLINE"),
        ("old", 409, "MACHINE_INCOMPATIBLE"),
    ] {
        let path = format!("/api/machines/{id}/api/files/list?path=%2Fx");
        let r = a.req("GET", &path, &[("Cookie", &cookie)], None);
        assert_eq!(r.status, status, "{id}: {}", r.body);
        assert_eq!(r.code(), code, "{id}");
    }
}

#[test]
fn a_browser_reads_another_cores_folder() {
    let (a, cookie) = core();
    let b = TestCore::start(&[]);
    let dir = b.home().join("shared");
    fs::create_dir_all(dir.join("sub")).unwrap();
    fs::write(dir.join("notes.md"), b"hi").unwrap();
    connect_to(&a, "m1", &b);
    let path = format!(
        "/api/machines/m1/api/files/list?path={}",
        encode(&dir.to_string_lossy())
    );
    let r = a.req("GET", &path, &[("Cookie", &cookie)], None);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(
        r.json()["entries"],
        json!([
            {"name": "sub", "kind": "dir", "hidden": false, "lock": null, "inside": false},
            {"name": "notes.md", "kind": "file", "hidden": false, "lock": null},
        ])
    );
}

#[test]
fn file_links_stay_on_this_core() {
    let (a, cookie) = core();
    let remote = ok_remote(&a);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    for rest in ["files/link", "files/link/resolve"] {
        let path = format!("/api/machines/m1/api/{rest}");
        let r = send(&a, "POST", &path, &[("Cookie", &cookie)], Some("{}"));
        assert_eq!(r.status, 404, "{rest}: {}", r.body);
        assert_eq!(r.code(), "NOT_FORWARDED", "{rest}");
    }
    for rest in ["files/link", "files/link/resolve"] {
        assert!(remote.seen_at(&format!("/api/{rest}")).is_empty(), "{rest}");
    }
    let r = a.req(
        "GET",
        "/api/machines/m1/api/files/list?path=%2Fx",
        &[("Cookie", &cookie)],
        None,
    );
    assert_eq!(r.status, 200, "{}", r.body);
}
