#![cfg(feature = "testing")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::{JSON, Resp, Socket, TestCore, next, sign_in, try_connect};
use hub_base::clock::Clock;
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

fn listed_ids(c: &TestCore, cookie: &str) -> Vec<String> {
    list(c, cookie)
        .iter()
        .map(|i| i["id"].as_str().unwrap().to_string())
        .collect()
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
fn the_list_is_newest_first() {
    let (c, cookie) = core();
    let first = c.home().join("first.txt");
    let second = c.home().join("second");
    fs::write(&first, b"12345").unwrap();
    fs::create_dir(&second).unwrap();
    let a = trash(&c, &cookie, &first);
    c.clock.advance(10);
    let b = trash(&c, &cookie, &second);
    let items = list(&c, &cookie);
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["id"], b);
    assert_eq!(items[1]["id"], a);
    let at = c.clock.now() * 1000;
    assert_eq!(items[0]["name"], "second");
    assert_eq!(items[0]["original"], normalized(&c, &second));
    assert_eq!(items[0]["kind"], "dir");
    assert_eq!(items[0]["at"], at);
    assert_eq!(items[0]["reason"], "deleted");
    assert_eq!(items[1]["kind"], "file");
    assert_eq!(items[1]["at"], at - 10_000);
    for item in &items {
        assert!(item["size"].is_null() || item["size"].is_u64(), "{item}");
    }
    eventually("the size is counted", || {
        list(&c, &cookie)
            .iter()
            .any(|i| i["id"] == a && i["size"] == 5)
    });

    let id = ulid::Ulid::from_parts((c.clock.now() * 1000 + 1) as u64, 7).to_string();
    let root = c.data_dir().join("trash");
    fs::write(root.join("files").join(&id), b"old").unwrap();
    c.db()
        .execute(
            "INSERT INTO trash_items (id, root, original, name, kind, size, at, reason)
             VALUES (?1, ?2, ?3, 'old.txt', 'file', 3, ?4, 'replaced')",
            rusqlite::params![
                id,
                root.to_string_lossy(),
                c.home().join("old.txt").to_string_lossy(),
                c.clock.now() * 1000 + 1
            ],
        )
        .unwrap();
    let items = list(&c, &cookie);
    assert_eq!(items[0]["id"], id);
    assert_eq!(items[0]["reason"], "replaced");
}

#[test]
fn the_list_leaves_out_what_is_30_days_old() {
    let (c, cookie) = core();
    let file = c.home().join("old.txt");
    fs::write(&file, b"x").unwrap();
    trash(&c, &cookie, &file);
    c.clock.advance(30 * 86_400 + 1);
    let cookie = sign_in(&c);
    assert!(list(&c, &cookie).is_empty());
    assert_eq!(rows(&c), 1);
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

#[test]
fn restoring_makes_the_folders_again() {
    let (c, cookie) = core();
    let a = c.home().join("a");
    fs::create_dir_all(a.join("b")).unwrap();
    let file = a.join("b").join("c.txt");
    fs::write(&file, b"c").unwrap();
    let id = trash(&c, &cookie, &file);
    let r = delete(&c, &cookie, &[&a], true);
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(!a.exists());
    let body = restore(&c, &cookie, &json!({ "ids": [id] }));
    assert_eq!(body["items"][0]["path"], normalized(&c, &file));
    assert_eq!(fs::read(&file).unwrap(), b"c");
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

#[cfg(unix)]
#[test]
fn an_item_that_cannot_go_back_stays() {
    use std::os::unix::fs::PermissionsExt;
    let (c, cookie) = core();
    let p = c.home().join("p");
    fs::create_dir_all(p.join("q")).unwrap();
    let file = p.join("q").join("x.txt");
    fs::write(&file, b"x").unwrap();
    let id = trash(&c, &cookie, &file);
    fs::remove_dir(p.join("q")).unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o555)).unwrap();
    let body = restore(&c, &cookie, &json!({ "ids": [id] }));
    fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(
        body["items"][0]["error"]["code"], "PERMISSION_DENIED",
        "{body}"
    );
    assert_eq!(listed_ids(&c, &cookie), vec![id.clone()]);
    assert!(in_trash(&c, &id).is_file());
}

#[test]
fn deleting_from_the_trash_and_emptying_it() {
    let (c, cookie) = core();
    let mut ids = Vec::new();
    for name in ["a.txt", "b.txt", "c"] {
        let p = c.home().join(name);
        if name == "c" {
            fs::create_dir_all(p.join("in")).unwrap();
            fs::write(p.join("in").join("f"), b"f").unwrap();
        } else {
            fs::write(&p, b"x").unwrap();
        }
        ids.push(trash(&c, &cookie, &p));
    }
    let mut socket = events(&c);
    let r = post(
        &c,
        &cookie,
        "/api/files/trash/delete",
        &json!({"ids": [ids[0], "01JF0000000000000000000000"]}),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json(), json!({}));
    assert!(!listed_ids(&c, &cookie).contains(&ids[0]));
    assert_trash_event(&mut socket);
    eventually("the item is deleted", || !in_trash(&c, &ids[0]).exists());
    assert_error(
        &post(&c, &cookie, "/api/files/trash/delete", &json!({"ids": "x"})),
        400,
        "BAD_REQUEST",
    );

    let r = post(&c, &cookie, "/api/files/trash/empty", &json!({}));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json(), json!({}));
    assert!(list(&c, &cookie).is_empty());
    assert_eq!(rows(&c), 0);
    eventually("the items are deleted", || {
        ids.iter().all(|id| !in_trash(&c, id).exists())
    });
}
