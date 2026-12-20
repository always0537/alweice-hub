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
use hub_core::clock::Clock;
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

/// Puts `~/b.txt` in the trash and makes `~/a.txt`; the id in the trash.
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

/// Deletes `path` into the trash; its id.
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

    // A replaced item, as copy, move and upload put one in.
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
    // Past the idle lock: a new sign-in.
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

/// `report.md` in the trash, with a new `report.md` where it was; the id.
fn clash(c: &TestCore, cookie: &str, dir: &str) -> (String, PathBuf) {
    let folder = c.home().join(dir);
    fs::create_dir_all(&folder).unwrap();
    let report = folder.join("report.md");
    fs::write(&report, b"old").unwrap();
    let id = trash(c, cookie, &report);
    fs::write(&report, b"new").unwrap();
    (id, report)
}

#[test]
fn a_clash_at_the_top_asks_first() {
    let (c, cookie) = core();
    let (id, report) = clash(&c, &cookie, "one");
    let free = c.home().join("free.txt");
    fs::write(&free, b"free").unwrap();
    let free_id = trash(&c, &cookie, &free);
    let body = restore(&c, &cookie, &json!({ "ids": [id, free_id] }));
    assert_eq!(
        body,
        json!({"conflicts": [
            {"id": id, "rel": "", "existing": "file", "incoming": "file"}
        ]})
    );
    // Nothing moved, not even the item without a clash.
    assert_eq!(fs::read(&report).unwrap(), b"new");
    assert!(!free.exists());
    assert_eq!(rows(&c), 2);

    // Keep both.
    let body = restore(
        &c,
        &cookie,
        &json!({ "ids": [id, free_id], "answers": { id.clone(): "keep" } }),
    );
    let kept = report.with_file_name("report (1).md");
    assert_eq!(
        body,
        json!({"items": [
            {"id": id, "path": normalized(&c, &kept)},
            {"id": free_id, "path": normalized(&c, &free)},
        ]})
    );
    assert_eq!(fs::read(&kept).unwrap(), b"old");
    assert_eq!(fs::read(&report).unwrap(), b"new");
    assert!(list(&c, &cookie).is_empty());
}

#[test]
fn replacing_at_the_top_trashes_the_new_one() {
    let (c, cookie) = core();
    let (id, report) = clash(&c, &cookie, "two");
    let body = restore(
        &c,
        &cookie,
        &json!({ "ids": [id], "answers": { id.clone(): "replace" } }),
    );
    assert_eq!(body["items"][0]["path"], normalized(&c, &report));
    assert_eq!(fs::read(&report).unwrap(), b"old");
    let items = list(&c, &cookie);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["reason"], "replaced");
    assert_eq!(items[0]["original"], normalized(&c, &report));
    let new_id = items[0]["id"].as_str().unwrap();
    assert_eq!(fs::read(in_trash(&c, new_id)).unwrap(), b"new");
}

#[test]
fn skipping_at_the_top_leaves_it_in_the_trash() {
    let (c, cookie) = core();
    let (id, report) = clash(&c, &cookie, "three");
    for answers in [json!({}), json!({ id.clone(): "skip" })] {
        let body = restore(&c, &cookie, &json!({ "ids": [id], "answers": answers }));
        assert_eq!(body, json!({"items": []}));
        assert_eq!(fs::read(&report).unwrap(), b"new");
        assert_eq!(listed_ids(&c, &cookie), vec![id.clone()]);
    }
}

/// `proj/` (`a.txt`, `b.txt`, `sub/c.txt`) in the trash, and a new `proj/` with another `a.txt`.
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

#[test]
fn folders_merge_and_a_replace_trashes_the_new_file() {
    let (c, cookie) = core();
    let (id, proj) = project(&c, &cookie, "two");
    let body = restore(
        &c,
        &cookie,
        &json!({ "ids": [id], "answers": { format!("{id}/a.txt"): "replace" } }),
    );
    assert_eq!(
        body,
        json!({"items": [{"id": id, "path": normalized(&c, &proj)}]})
    );
    assert_eq!(fs::read(proj.join("a.txt")).unwrap(), b"old a");
    let items = list(&c, &cookie);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["reason"], "replaced");
    let new_id = items[0]["id"].as_str().unwrap();
    assert_eq!(fs::read(in_trash(&c, new_id)).unwrap(), b"new");
}

#[test]
fn an_id_not_in_the_trash_is_item_gone() {
    let (c, cookie) = core();
    let body = restore(&c, &cookie, &json!({"ids": ["01JF0000000000000000000000"]}));
    assert_eq!(body["items"][0]["id"], "01JF0000000000000000000000");
    assert_eq!(body["items"][0]["error"]["code"], "ITEM_GONE");
    for bad in [
        json!({}),
        json!({"ids": "x"}),
        json!({"ids": ["x"], "answers": []}),
    ] {
        assert_error(&post(&c, &cookie, RESTORE, &bad), 400, "BAD_REQUEST");
    }
    let ids: Vec<String> = (0..=1000).map(|i| i.to_string()).collect();
    assert_error(
        &post(&c, &cookie, RESTORE, &json!({ "ids": ids })),
        400,
        "BAD_REQUEST",
    );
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

#[test]
fn a_start_clears_what_is_30_days_old() {
    let (mut c, cookie) = core();
    let old = c.home().join("old.txt");
    fs::write(&old, b"x").unwrap();
    let old_id = trash(&c, &cookie, &old);
    c.clock.advance(30 * 86_400 + 1);
    c.restart();
    let cookie = sign_in(&c);
    assert_eq!(rows(&c), 0);
    assert!(list(&c, &cookie).is_empty());
    // The items go in the background, after the core is up.
    eventually("the old item is deleted", || {
        !in_trash(&c, &old_id).exists()
    });

    let young = c.home().join("young.txt");
    fs::write(&young, b"y").unwrap();
    let young_id = trash(&c, &cookie, &young);
    c.clock.advance(30 * 86_400 - 10);
    c.restart();
    let cookie = sign_in(&c);
    assert_eq!(listed_ids(&c, &cookie), vec![young_id.clone()]);
    assert!(in_trash(&c, &young_id).is_file());
}

#[test]
fn a_start_clears_orphans() {
    let (mut c, cookie) = core();
    let kept = c.home().join("kept.txt");
    fs::write(&kept, b"k").unwrap();
    let kept_id = trash(&c, &cookie, &kept);
    let ms = |secs: i64| (secs * 1000) as u64;
    let now = c.clock.now();
    let old = ulid::Ulid::from_parts(ms(now - 2 * 3600), 1).to_string();
    let new = ulid::Ulid::from_parts(ms(now - 10 * 60), 2).to_string();
    for name in [&old, &new] {
        fs::write(trash_files(&c).join(name), b"orphan").unwrap();
    }
    fs::write(trash_files(&c).join("notes.txt"), b"n").unwrap();
    c.restart();
    eventually("the old orphan is deleted", || {
        !trash_files(&c).join(&old).exists()
    });
    assert!(trash_files(&c).join(&new).exists());
    assert!(trash_files(&c).join("notes.txt").exists());
    assert!(in_trash(&c, &kept_id).is_file());
}
