//! `/api/files/*` routes that change files (PRD-38) and the zip of several items, of another
//! machine through the forward; and a listing of the folder that also holds the web folder, which
//! only the whole core has. The other tests of these routes are in hub-files.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::Path;

use common::machines::{connect_route, connect_to, route_to};
use common::remote::ok_remote;
use common::{JSON, Resp, TestCore, sign_in};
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

const VIA: (&str, &str) = ("X-Alweice-Via", "browser");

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

fn names_in(dir: &Path) -> Vec<String> {
    let mut found: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    found.sort();
    found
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

/// The routes that change files, each with a body that would work.
fn changes(c: &TestCore) -> [(&'static str, Value); 2] {
    let home = c.home();
    [
        (
            "mkdir",
            json!({"path": home.to_string_lossy(), "name": "made"}),
        ),
        (
            "rename",
            json!({"path": home.join("a.txt").to_string_lossy(), "name": "b.txt"}),
        ),
    ]
}

#[test]
fn a_browser_changes_another_cores_files() {
    let (a, cookie) = core();
    let b = TestCore::start(&[]);
    fs::write(b.home().join("a.txt"), b"a").unwrap();
    connect_to(&a, "m1", &b);
    for (route, body) in changes(&b) {
        let r = post(
            &a,
            &cookie,
            &format!("/api/machines/m1/api/files/{route}"),
            &body,
        );
        assert_eq!(r.status, 200, "{route}: {}", r.body);
    }
    assert_eq!(names_in(&b.home()), ["b.txt", "made"]);
}

#[test]
fn this_cores_token_never_changes_a_remote_machines_files() {
    let (a, _) = core();
    let remote = ok_remote(&a);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    let bearer = a.bearer();
    for (route, body) in changes(&a) {
        let path = format!("/api/machines/m1/api/files/{route}");
        let body = body.to_string();
        for auth in [
            vec![("Authorization", bearer.as_str()), JSON],
            vec![("Authorization", bearer.as_str()), VIA, JSON],
        ] {
            let r = a.req("POST", &path, &auth, Some(&body));
            assert_error(&r, 403, "BROWSER_ONLY");
        }
        assert!(
            remote.seen_at(&format!("/api/files/{route}")).is_empty(),
            "{route}"
        );
    }
}

fn batch(c: &TestCore, cookie: &str, prefix: &str, body: &Value) -> Resp {
    post(
        c,
        cookie,
        &format!("{prefix}/api/files/download/batch"),
        body,
    )
}

fn fetch(c: &TestCore, cookie: &str, prefix: &str, code: &str) -> Resp {
    let url = format!("{prefix}/api/files/download?batch={code}");
    c.req("GET", &url, &[("Cookie", cookie)], None)
}

fn strings(paths: &[&Path]) -> Vec<String> {
    paths
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect()
}

fn unzip(bytes: &[u8]) -> Vec<(String, Option<Vec<u8>>)> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    (0..archive.len())
        .map(|i| {
            let mut entry = archive.by_index(i).unwrap();
            let name = entry.name().unwrap().into_owned();
            if entry.is_dir() {
                (name, None)
            } else {
                let mut bytes = Vec::new();
                std::io::Read::read_to_end(&mut entry, &mut bytes).unwrap();
                (name, Some(bytes))
            }
        })
        .collect()
}

fn zip_names(r: &Resp) -> Vec<String> {
    unzip(&r.bytes).into_iter().map(|(n, _)| n).collect()
}

/// `<home>/shots` with `a.png` and the folder `b` (`b/c.txt`, `b/d/e.txt`).
fn shots(c: &TestCore) -> std::path::PathBuf {
    let shots = c.home().join("shots");
    fs::create_dir_all(shots.join("b/d")).unwrap();
    fs::write(shots.join("a.png"), b"png").unwrap();
    fs::write(shots.join("b/c.txt"), b"c").unwrap();
    fs::write(shots.join("b/d/e.txt"), b"e").unwrap();
    shots
}

#[test]
fn a_browser_downloads_several_items_of_another_core() {
    let (a, cookie) = core();
    let b = TestCore::start(&[]);
    let shots = shots(&b);
    connect_to(&a, "m1", &b);
    let paths = strings(&[&shots.join("a.png"), &shots.join("b")]);
    let r = batch(&a, &cookie, "/api/machines/m1", &json!({ "paths": paths }));
    assert_eq!(r.status, 200, "{}", r.body);
    let code = r.json()["code"].as_str().unwrap().to_string();
    let r = fetch(&a, &cookie, "/api/machines/m1", &code);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(
        zip_names(&r),
        ["a.png", "b/", "b/c.txt", "b/d/", "b/d/e.txt"]
    );
}
