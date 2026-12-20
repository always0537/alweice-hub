//! Uploading files (PRD-38) over real HTTP, through the whole router: the check before an
//! upload (`/api/files/upload/plan`), the streamed upload of one file (`/api/files/upload`),
//! and an upload forwarded to another machine.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::Path;

use common::{JSON, Resp, TestCore, sign_in};
use serde_json::{Value, json};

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

fn plan(c: &TestCore, cookie: &str, dest: &Path, items: Value) -> Resp {
    let body = json!({"dest": dest.to_string_lossy(), "items": items}).to_string();
    c.req(
        "POST",
        "/api/files/upload/plan",
        &[("Cookie", cookie), JSON],
        Some(&body),
    )
}

#[test]
fn a_plan_names_targets_and_conflicts_and_creates_nothing() {
    let (c, cookie) = core();
    let dest = c.home().join("dest");
    fs::create_dir_all(dest.join("shots")).unwrap();
    fs::write(dest.join("shots").join("a_b.png"), b"old").unwrap();
    let r = plan(
        &c,
        &cookie,
        &dest,
        json!([
            {"rel": "shots/a:b.png", "kind": "file", "size": 1024},
            {"rel": "shots/c.png", "kind": "file", "size": 1},
            {"rel": "empty", "kind": "dir", "size": 0},
        ]),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.header("cache-control"), Some("no-store"));
    let body = r.json();
    #[cfg(windows)]
    {
        assert_eq!(
            body["items"][0],
            json!({"rel": "shots/a:b.png", "target": "shots/a_b.png", "renamed": true})
        );
        assert_eq!(
            body["conflicts"],
            json!([{"rel": "shots/a_b.png", "existing": "file", "incoming": "file"}])
        );
    }
    #[cfg(not(windows))]
    {
        assert_eq!(
            body["items"][0],
            json!({"rel": "shots/a:b.png", "target": "shots/a:b.png", "renamed": false})
        );
        assert_eq!(body["conflicts"], json!([]));
    }
    assert_eq!(
        body["items"][1],
        json!({"rel": "shots/c.png", "target": "shots/c.png", "renamed": false})
    );
    assert_eq!(
        body["items"][2],
        json!({"rel": "empty", "target": "empty", "renamed": false})
    );
    assert!(!dest.join("empty").exists());
    assert!(!dest.join("shots").join("c.png").exists());
}

#[test]
fn a_folder_meeting_a_file_is_one_conflict() {
    let (c, cookie) = core();
    let dest = c.home().join("dest");
    fs::create_dir_all(&dest).unwrap();
    fs::write(dest.join("shots"), b"a file").unwrap();
    let r = plan(
        &c,
        &cookie,
        &dest,
        json!([
            {"rel": "shots/a.png", "kind": "file", "size": 1},
            {"rel": "shots/b/c.png", "kind": "file", "size": 1},
        ]),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(
        r.json()["conflicts"],
        json!([{"rel": "shots", "existing": "file", "incoming": "dir"}])
    );
}

#[cfg(windows)]
#[test]
fn a_plan_renames_a_reserved_folder_name() {
    let (c, cookie) = core();
    let dest = c.home().join("dest");
    fs::create_dir_all(&dest).unwrap();
    let r = plan(
        &c,
        &cookie,
        &dest,
        json!([{"rel": "CON/x.txt", "kind": "file", "size": 1}]),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["items"][0]["target"], "CON_/x.txt");
    assert_eq!(r.json()["items"][0]["renamed"], true);
}

#[test]
fn plan_errors() {
    let (c, cookie) = core();
    let one = || json!([{"rel": "a.txt", "kind": "file", "size": 1}]);
    assert_error(&plan(&c, &cookie, &c.data_dir(), one()), 403, "PATH_LOCKED");
    assert_error(
        &plan(&c, &cookie, &c.home().join("missing"), one()),
        404,
        "DIR_NOT_FOUND",
    );
    fs::write(c.home().join("f.txt"), b"x").unwrap();
    assert_error(
        &plan(&c, &cookie, &c.home().join("f.txt"), one()),
        400,
        "NOT_A_DIR",
    );
    for rel in ["a//b", "../x", "a/./b", ""] {
        let r = plan(
            &c,
            &cookie,
            &c.home(),
            json!([{"rel": rel, "kind": "file", "size": 1}]),
        );
        assert_error(&r, 400, "BAD_REQUEST");
    }
    let r = plan(
        &c,
        &cookie,
        &c.home(),
        json!([{"rel": "a", "kind": "link", "size": 1}]),
    );
    assert_error(&r, 400, "BAD_REQUEST");
    let many: Vec<Value> = (0..5001)
        .map(|i| json!({"rel": format!("f{i}.txt"), "kind": "file", "size": 1}))
        .collect();
    let r = plan(&c, &cookie, &c.home(), Value::Array(many));
    assert_error(&r, 413, "PAYLOAD_TOO_LARGE");
}
