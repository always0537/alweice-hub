//! The trash routes (PRD-38 I7 to I11) of another machine, through the forward. The other tests of
//! the trash are in hub-files.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::PathBuf;

use common::machines::{connect_route, connect_to, route_to};
use common::remote::ok_remote;
use common::{JSON, Resp, TestCore, sign_in};
use serde_json::{Value, json};

const VIA: (&str, &str) = ("X-Alweice-Via", "browser");
const DELETE: &str = "/api/files/delete";

/// A core with a password, and the cookie of a browser signed in to it.
fn core() -> (TestCore, String) {
    let c = TestCore::start(&[]);
    c.set_password(common::live::PASSWORD);
    let cookie = sign_in(&c);
    (c, cookie)
}

fn post(c: &TestCore, cookie: &str, path: &str, body: &Value) -> Resp {
    c.req(
        "POST",
        path,
        &[("Cookie", cookie), JSON],
        Some(&body.to_string()),
    )
}

fn assert_error(r: &Resp, status: u16, code: &str) {
    assert_eq!(r.status, status, "{}", r.body);
    assert_eq!(r.code(), code, "{}", r.body);
}

fn trash_files(c: &TestCore) -> PathBuf {
    c.data_dir().join("trash").join("files")
}

fn in_trash(c: &TestCore, id: &str) -> PathBuf {
    trash_files(c).join(id)
}

fn rows(c: &TestCore) -> i64 {
    c.db()
        .query_row("SELECT COUNT(*) FROM trash_items", [], |r| r.get(0))
        .unwrap()
}

/// Each trash route with a body that would change something; `id` is in the trash.
fn routes(c: &TestCore, id: &str) -> Vec<(&'static str, &'static str, Value)> {
    vec![
        (
            "POST",
            "delete",
            json!({"paths": [c.home().join("a.txt").to_string_lossy()]}),
        ),
        ("GET", "trash", json!(null)),
        ("POST", "trash/restore", json!({ "ids": [id] })),
        ("POST", "trash/delete", json!({ "ids": [id] })),
        ("POST", "trash/empty", json!({})),
    ]
}

fn send(c: &TestCore, method: &str, path: &str, headers: &[(&str, &str)], body: &Value) -> Resp {
    let body = body.to_string();
    let body = (method == "POST").then_some(body.as_str());
    c.req(method, path, headers, body)
}

#[test]
fn this_cores_token_never_reaches_a_remote_trash() {
    let (a, _) = core();
    let remote = ok_remote(&a);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    let bearer = a.bearer();
    for (method, route, body) in routes(&a, "01JF0000000000000000000000") {
        let path = format!("/api/machines/m1/api/files/{route}");
        for auth in [
            vec![("Authorization", bearer.as_str()), JSON],
            vec![("Authorization", bearer.as_str()), VIA, JSON],
        ] {
            let r = send(&a, method, &path, &auth, &body);
            assert_error(&r, 403, "BROWSER_ONLY");
        }
        assert!(
            remote.seen_at(&format!("/api/files/{route}")).is_empty(),
            "{route}"
        );
    }
}

#[test]
fn a_browser_deletes_into_another_cores_trash() {
    let (a, cookie) = core();
    let b = TestCore::start(&[]);
    let file = b.home().join("a.txt");
    fs::write(&file, b"a").unwrap();
    connect_to(&a, "m1", &b);
    let r = post(
        &a,
        &cookie,
        &format!("/api/machines/m1{DELETE}"),
        &json!({"paths": [file.to_string_lossy()]}),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    let id = r.json()["items"][0]["trashId"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(!file.exists());
    assert_eq!(fs::read(in_trash(&b, &id)).unwrap(), b"a");
    assert_eq!(rows(&b), 1);
    assert_eq!(rows(&a), 0);
}
