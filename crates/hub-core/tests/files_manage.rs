//! `/api/files/*` routes that change files (PRD-38) over real HTTP, against a temporary home
//! folder: what Hub keeps from being changed, creating folders, renaming, and downloading
//! several items as one zip.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::Path;

use common::{TestCore, sign_in};
use serde_json::{Value, json};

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

fn list(c: &TestCore, cookie: &str, path: &Path) -> Value {
    let url = format!("/api/files/list?path={}", encode(&path.to_string_lossy()));
    let r = c.req("GET", &url, &[("Cookie", cookie)], None);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()
}

fn entry<'a>(body: &'a Value, name: &str) -> &'a Value {
    body["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["name"] == name)
        .unwrap_or_else(|| panic!("no {name} in {body}"))
}

#[test]
fn a_listing_says_what_hub_keeps() {
    let (c, cookie) = core();
    let tmp = c.dir.path();
    fs::write(tmp.join("loose.txt"), b"x").unwrap();

    let top = list(&c, &cookie, tmp);
    assert_eq!(top["lock"], Value::Null);
    // `<tmp>` holds the data folder, so it is above it.
    assert_eq!(top["selfLock"], "hub");
    assert_eq!(entry(&top, "data")["lock"], "hub");
    assert_eq!(entry(&top, "data")["inside"], true);
    assert_eq!(entry(&top, "home")["lock"], "root");
    assert_eq!(entry(&top, "home")["inside"], false);
    assert_eq!(entry(&top, "web")["lock"], Value::Null);
    assert_eq!(entry(&top, "web")["inside"], false);
    let file = entry(&top, "loose.txt");
    assert_eq!(file["lock"], Value::Null);
    assert!(file.get("inside").is_none(), "{file}");

    let data = list(&c, &cookie, &c.data_dir());
    assert_eq!(data["lock"], "inside");
    assert_eq!(data["selfLock"], "hub");
    let entries = data["entries"].as_array().unwrap();
    assert!(!entries.is_empty());
    for e in entries {
        assert_eq!(e["lock"], "hub", "{e}");
    }

    let home = list(&c, &cookie, &c.home());
    assert_eq!(home["lock"], Value::Null);
    assert_eq!(home["selfLock"], "root");
}

#[test]
fn a_listing_knows_the_trash_folders() {
    let (c, cookie) = core();
    let trash = c.home().join(".alweice-trash-x");
    fs::create_dir_all(&trash).unwrap();
    c.db()
        .execute(
            "INSERT INTO trash_roots (root) VALUES (?1)",
            [trash.to_string_lossy()],
        )
        .unwrap();

    let home = list(&c, &cookie, &c.home());
    assert_eq!(entry(&home, ".alweice-trash-x")["lock"], "trash");
    assert_eq!(entry(&home, ".alweice-trash-x")["inside"], true);
    let inside = list(&c, &cookie, &trash);
    assert_eq!(inside["lock"], "inside");
    assert_eq!(inside["selfLock"], "trash");
}

#[test]
fn folder_browsing_does_not_show_locks() {
    let (c, _) = core();
    fs::create_dir_all(c.home().join("work")).unwrap();
    let url = format!("/api/dirs?path={}", encode(&c.home().to_string_lossy()));
    let r = c.req("GET", &url, &[("Authorization", &c.bearer())], None);
    assert_eq!(r.status, 200, "{}", r.body);
    let body = r.json();
    let mut keys: Vec<&str> = body
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(keys, ["dirs", "parent", "path", "roots"]);
    assert_eq!(body["dirs"], json!(["work"]));
}
