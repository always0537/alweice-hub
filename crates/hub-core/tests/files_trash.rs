//! The trash routes (PRD-38 I7 to I11) over real HTTP, against a temporary home folder. The home
//! and data folders are on one drive, so everything deleted goes to `<data>/trash`.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::machines::{connect_route, connect_to, route_to};
use common::remote::ok_remote;
use common::{JSON, Resp, Socket, TestCore, next, sign_in, try_connect};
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

/// `path` as the core spells it.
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

/// The event socket, from now on.
fn events(c: &TestCore) -> Socket {
    let since = c.sessions().seq();
    try_connect(
        c,
        &format!("since={since}"),
        &[("Authorization", &c.bearer())],
    )
    .unwrap_or_else(|e| panic!("{e:?}"))
}

/// The next `files.trash` event, within 20 seconds.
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

/// The next event is `{"type":"files.trash","session":null,"data":{}}` (the socket adds where and
/// when it was sent).
fn assert_trash_event(socket: &mut Socket) {
    let event = trash_event(socket);
    assert_eq!(event["session"], Value::Null, "{event}");
    assert_eq!(event["data"], json!({}), "{event}");
}

#[test]
fn deleting_moves_items_into_the_trash() {
    let (c, cookie) = core();
    let file = c.home().join("a.png");
    let dir = c.home().join("old");
    fs::write(&file, b"png").unwrap();
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("in.txt"), b"in").unwrap();
    let mut socket = events(&c);
    let r = delete(&c, &cookie, &[&file, &dir], false);
    assert_eq!(r.status, 200, "{}", r.body);
    let items = r.json()["items"].as_array().unwrap().clone();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["path"], normalized(&c, &file));
    assert_eq!(items[1]["path"], normalized(&c, &dir));
    let a = items[0]["trashId"].as_str().unwrap();
    let b = items[1]["trashId"].as_str().unwrap();
    assert!(fs::symlink_metadata(&file).is_err());
    assert!(fs::symlink_metadata(&dir).is_err());
    assert_eq!(fs::read(in_trash(&c, a)).unwrap(), b"png");
    assert_eq!(fs::read(in_trash(&c, b).join("in.txt")).unwrap(), b"in");
    assert_trash_event(&mut socket);
}

#[test]
fn each_item_fails_on_its_own() {
    let (c, cookie) = core();
    let here = c.home().join("here.txt");
    let gone = c.home().join("gone.txt");
    let hubs = c.data_dir().join("hub.db");
    fs::write(&here, b"x").unwrap();
    let r = delete(&c, &cookie, &[&here, &gone, &hubs], false);
    assert_eq!(r.status, 200, "{}", r.body);
    let items = r.json()["items"].clone();
    assert!(items[0]["trashId"].is_string(), "{items}");
    assert_eq!(items[1]["error"]["code"], "ITEM_GONE");
    assert_eq!(items[2]["error"]["code"], "PATH_LOCKED");
    assert!(items[2]["error"]["message"].is_string());
    assert!(hubs.is_file());
    assert_eq!(rows(&c), 1);
}

#[cfg(windows)]
#[test]
fn a_file_another_program_holds_is_in_use() {
    use std::os::windows::fs::OpenOptionsExt;
    let (c, cookie) = core();
    let file = c.home().join("open.txt");
    fs::write(&file, b"x").unwrap();
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&file)
        .unwrap();
    let r = delete(&c, &cookie, &[&file], false);
    drop(held);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(
        r.json()["items"][0]["error"]["code"],
        "IN_USE",
        "{}",
        r.body
    );
    assert!(file.is_file());
    assert_eq!(rows(&c), 0);
}

#[test]
fn forever_deletes_without_the_trash() {
    let (c, cookie) = core();
    let file = c.home().join("a.txt");
    let dir = c.home().join("dir");
    fs::write(&file, b"a").unwrap();
    fs::create_dir_all(dir.join("sub")).unwrap();
    fs::write(dir.join("sub").join("b.txt"), b"b").unwrap();
    let r = delete(&c, &cookie, &[&file, &dir], true);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(
        r.json(),
        json!({"items": [
            {"path": normalized(&c, &file)},
            {"path": normalized(&c, &dir)},
        ]})
    );
    assert!(fs::symlink_metadata(&file).is_err());
    assert!(fs::symlink_metadata(&dir).is_err());
    assert_eq!(rows(&c), 0);
    assert!(!trash_files(&c).exists() || fs::read_dir(trash_files(&c)).unwrap().next().is_none());

    let hubs = c.data_dir().join("hub.db");
    let gone = c.home().join("gone");
    let r = delete(&c, &cookie, &[&hubs, &gone], true);
    let items = r.json()["items"].clone();
    assert_eq!(items[0]["error"]["code"], "PATH_LOCKED");
    assert_eq!(items[1]["error"]["code"], "ITEM_GONE");
    assert!(hubs.is_file());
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

#[test]
fn bad_delete_requests() {
    let (c, cookie) = core();
    let paths: Vec<String> = (0..=1000).map(|i| format!("~/f{i}")).collect();
    let r = post(&c, &cookie, DELETE, &json!({ "paths": paths }));
    assert_error(&r, 400, "BAD_REQUEST");
    for body in [
        json!({}),
        json!({"paths": "~/a"}),
        json!({"paths": [1]}),
        json!({"paths": ["~/a"], "forever": "yes"}),
    ] {
        let r = post(&c, &cookie, DELETE, &body);
        assert_error(&r, 400, "BAD_REQUEST");
    }
    fs::write(c.home().join("a.txt"), b"a").unwrap();
    let r = post(
        &c,
        &cookie,
        DELETE,
        &json!({"paths": ["~/a.txt", "relative/b.txt"]}),
    );
    assert_error(&r, 400, "DIR_NOT_ABSOLUTE");
    assert!(c.home().join("a.txt").is_file());
}

/// Each trash route with a body that would change something.
fn routes(c: &TestCore) -> Vec<(&'static str, &'static str, Value)> {
    vec![(
        "POST",
        "delete",
        json!({"paths": [c.home().join("a.txt").to_string_lossy()]}),
    )]
}

fn send(c: &TestCore, method: &str, path: &str, headers: &[(&str, &str)], body: &Value) -> Resp {
    let body = body.to_string();
    let body = (method == "POST").then_some(body.as_str());
    c.req(method, path, headers, body)
}

#[test]
fn the_trash_takes_a_browser() {
    let (c, _) = core();
    fs::write(c.home().join("a.txt"), b"a").unwrap();
    let bearer = c.bearer();
    for (method, route, body) in routes(&c) {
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
    assert_eq!(rows(&c), 0);
}

#[test]
fn a_locked_browser_changes_nothing_in_the_trash() {
    let (c, cookie) = core();
    fs::write(c.home().join("a.txt"), b"a").unwrap();
    let r = c.req("POST", "/api/lock", &[("Cookie", &cookie), JSON], None);
    assert_eq!(r.status, 204, "{}", r.body);
    for (method, route, body) in routes(&c) {
        let path = format!("/api/files/{route}");
        let r = send(&c, method, &path, &[("Cookie", &cookie), JSON], &body);
        assert_error(&r, 423, "LOCKED");
    }
    assert!(c.home().join("a.txt").is_file());
    assert_eq!(rows(&c), 0);
}

#[test]
fn this_cores_token_never_reaches_a_remote_trash() {
    let (a, _) = core();
    let remote = ok_remote(&a);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    let bearer = a.bearer();
    for (method, route, body) in routes(&a) {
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
