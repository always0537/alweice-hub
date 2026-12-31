#![cfg(feature = "test-hooks")]

mod common;

use std::fs;

use common::machines::{connect_route, connect_to, route_to};
use common::remote::ok_remote;
use common::{JSON, Resp, TestCore, sign_in};
use serde_json::json;

const VIA: (&str, &str) = ("X-Alweice-Via", "browser");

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

fn core() -> (TestCore, String) {
    let c = TestCore::start(&[]);
    c.set_password(common::live::PASSWORD);
    let cookie = sign_in(&c);
    (c, cookie)
}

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
