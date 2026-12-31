#![cfg(feature = "testing")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::{JSON, Resp, Socket, TestCore, next, sign_in, try_connect};
use serde_json::{Value, json};

const DELETE: &str = "/api/files/delete";

fn core() -> (TestCore, String) {
    let c = common::start();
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

fn delete(c: &TestCore, cookie: &str, paths: &[&Path], forever: bool) -> Resp {
    let paths: Vec<String> = paths
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    post(
        c,
        cookie,
        DELETE,
        &json!({"paths": paths, "forever": forever}),
    )
}

fn normalized(c: &TestCore, path: &Path) -> String {
    hub_platform::normalize_dir(&path.to_string_lossy(), &c.home())
        .unwrap()
        .to_string_lossy()
        .into_owned()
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

fn events(c: &TestCore) -> Socket {
    let since = c.state().bus.seq();
    try_connect(
        c,
        &format!("since={since}"),
        &[("Authorization", &c.bearer())],
    )
    .unwrap_or_else(|e| panic!("{e:?}"))
}

fn trash_event(socket: &mut Socket) -> Value {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        assert!(Instant::now() < deadline, "no files.trash");
        let message = next(socket);
        if message["type"] == "files.trash" {
            return message;
        }
    }
}

fn assert_trash_event(socket: &mut Socket) {
    let event = trash_event(socket);
    assert_eq!(event["session"], Value::Null, "{event}");
    assert_eq!(event["data"], json!({}), "{event}");
}

#[cfg(unix)]
#[test]
fn forever_deletes_a_link_not_its_folder() {
    let (c, cookie) = core();
    let target = c.home().join("target");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("keep.txt"), b"keep").unwrap();
    let link = c.home().join("link");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let r = delete(&c, &cookie, &[&link], true);
    assert_eq!(r.json()["items"][0], json!({"path": normalized(&c, &link)}));
    assert!(fs::symlink_metadata(&link).is_err());
    assert_eq!(fs::read(target.join("keep.txt")).unwrap(), b"keep");
}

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

fn seed(c: &TestCore, cookie: &str) -> String {
    fs::write(c.home().join("a.txt"), b"a").unwrap();
    let b = c.home().join("b.txt");
    fs::write(&b, b"b").unwrap();
    let r = delete(c, cookie, &[&b], false);
    r.json()["items"][0]["trashId"]
        .as_str()
        .unwrap()
        .to_string()
}

fn send(c: &TestCore, method: &str, path: &str, headers: &[(&str, &str)], body: &Value) -> Resp {
    let body = body.to_string();
    let body = (method == "POST").then_some(body.as_str());
    c.req(method, path, headers, body)
}

#[test]
fn the_trash_takes_a_browser() {
    let (c, cookie) = core();
    let id = seed(&c, &cookie);
    let bearer = c.bearer();
    for (method, route, body) in routes(&c, &id) {
        let path = format!("/api/files/{route}");
        let r = send(
            &c,
            method,
            &path,
            &[("Authorization", &bearer), JSON],
            &body,
        );
        assert_error(&r, 403, "BROWSER_ONLY");
        let r = send(&c, method, &path, &[JSON], &body);
        assert_eq!(r.status, 401, "{route}: {}", r.body);
    }
    assert!(c.home().join("a.txt").is_file());
    assert_eq!(rows(&c), 1);
    assert!(in_trash(&c, &id).is_file());
}

#[test]
fn a_locked_browser_changes_nothing_in_the_trash() {
    let (c, cookie) = core();
    let id = seed(&c, &cookie);
    let r = c.req("POST", "/api/lock", &[("Cookie", &cookie), JSON], None);
    assert_eq!(r.status, 204, "{}", r.body);
    for (method, route, body) in routes(&c, &id) {
        let path = format!("/api/files/{route}");
        let r = send(&c, method, &path, &[("Cookie", &cookie), JSON], &body);
        assert_error(&r, 423, "LOCKED");
    }
    assert!(c.home().join("a.txt").is_file());
    assert_eq!(rows(&c), 1);
    assert!(in_trash(&c, &id).is_file());
}

const LIST: &str = "/api/files/trash";
const RESTORE: &str = "/api/files/trash/restore";

fn list(c: &TestCore, cookie: &str) -> Vec<Value> {
    let r = c.req("GET", LIST, &[("Cookie", cookie)], None);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["items"].as_array().unwrap().clone()
}

fn restore(c: &TestCore, cookie: &str, body: &Value) -> Value {
    let r = post(c, cookie, RESTORE, body);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()
}

fn trash(c: &TestCore, cookie: &str, path: &Path) -> String {
    let r = delete(c, cookie, &[path], false);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["items"][0]["trashId"]
        .as_str()
        .unwrap_or_else(|| panic!("{}", r.body))
        .to_string()
}

fn eventually(what: &str, check: impl FnMut() -> bool) {
    common::machines::eventually(Duration::from_secs(10), what, check);
}

#[test]
fn restoring_puts_an_item_back() {
    let (c, cookie) = core();
    let docs = c.home().join("docs");
    fs::create_dir(&docs).unwrap();
    let report = docs.join("report.md");
    fs::write(&report, b"report").unwrap();
    let id = trash(&c, &cookie, &report);
    let mut socket = events(&c);
    let body = restore(&c, &cookie, &json!({ "ids": [id] }));
    assert_eq!(
        body,
        json!({"items": [{"id": id, "path": normalized(&c, &report)}]})
    );
    assert_eq!(fs::read(&report).unwrap(), b"report");
    assert!(list(&c, &cookie).is_empty());
    assert!(!in_trash(&c, &id).exists());
    assert_trash_event(&mut socket);
}

fn project(c: &TestCore, cookie: &str, dir: &str) -> (String, PathBuf) {
    let proj = c.home().join(dir).join("proj");
    fs::create_dir_all(proj.join("sub")).unwrap();
    fs::write(proj.join("a.txt"), b"old a").unwrap();
    fs::write(proj.join("b.txt"), b"b").unwrap();
    fs::write(proj.join("sub").join("c.txt"), b"c").unwrap();
    let id = trash(c, cookie, &proj);
    fs::create_dir(&proj).unwrap();
    fs::write(proj.join("a.txt"), b"new").unwrap();
    (id, proj)
}

#[test]
fn folders_merge_and_a_skip_leaves_part_in_the_trash() {
    let (c, cookie) = core();
    let (id, proj) = project(&c, &cookie, "one");
    let body = restore(&c, &cookie, &json!({ "ids": [id] }));
    assert_eq!(
        body,
        json!({"conflicts": [
            {"id": id, "rel": "a.txt", "existing": "file", "incoming": "file"}
        ]})
    );
    let body = restore(
        &c,
        &cookie,
        &json!({ "ids": [id], "answers": { format!("{id}/a.txt"): "skip" } }),
    );
    assert_eq!(
        body,
        json!({"items": [{"id": id, "path": normalized(&c, &proj), "partial": true}]})
    );
    assert_eq!(fs::read(proj.join("b.txt")).unwrap(), b"b");
    assert_eq!(fs::read(proj.join("sub").join("c.txt")).unwrap(), b"c");
    assert_eq!(fs::read(proj.join("a.txt")).unwrap(), b"new");
    eventually("the size is counted again", || {
        list(&c, &cookie)
            .iter()
            .any(|i| i["id"] == id && i["size"] == 5)
    });

    let body = restore(
        &c,
        &cookie,
        &json!({ "ids": [id], "answers": { format!("{id}/a.txt"): "keep" } }),
    );
    assert_eq!(
        body,
        json!({"items": [{"id": id, "path": normalized(&c, &proj)}]})
    );
    assert_eq!(fs::read(proj.join("a (1).txt")).unwrap(), b"old a");
    assert_eq!(fs::read(proj.join("a.txt")).unwrap(), b"new");
    assert!(list(&c, &cookie).is_empty());
    assert!(!in_trash(&c, &id).exists());
}
