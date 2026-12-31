#![cfg(feature = "testing")]

mod common;

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use common::machines::browser;
use common::{JSON, Resp, Socket, TestCore, next, sign_in, try_connect};
use serde_json::{Value, json};

const VIA: (&str, &str) = ("X-Alweice-Via", "browser");
const PLAN: &str = "/api/files/transfer/plan";
const READ: &str = "/api/files/transfer/read";
const HASH: &str = "/api/files/transfer/hash";
const TRASH: &str = "/api/files/transfer/trash";

fn core() -> (TestCore, String) {
    let c = common::start();
    c.set_password(common::live::PASSWORD);
    let cookie = sign_in(&c);
    (c, cookie)
}

fn post(c: &TestCore, cookie: &str, path: &str, body: &Value) -> Resp {
    browser(c, cookie, "POST", path, Some(&body.to_string()))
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

fn read_path(path: &Path, offset: &str) -> String {
    format!(
        "{READ}?path={}&offset={offset}",
        encode(&path.to_string_lossy())
    )
}

#[cfg(unix)]
fn read(c: &TestCore, cookie: &str, path: &Path, offset: &str) -> Resp {
    browser(c, cookie, "GET", &read_path(path, offset), None)
}

#[cfg(unix)]
fn plan(c: &TestCore, cookie: &str, paths: &[&Path]) -> Vec<Value> {
    let paths: Vec<String> = paths
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    let r = post(c, cookie, PLAN, &json!({ "paths": paths }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.header("content-type"), Some("application/x-ndjson"));
    assert!(r.body.ends_with('\n'), "{}", r.body);
    r.body
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{e}: {l}")))
        .collect()
}

#[cfg(unix)]
#[test]
fn an_unreadable_folder_and_a_fifo_are_error_lines() {
    use std::os::unix::fs::PermissionsExt;
    let (c, cookie) = core();
    let data = c.home().join("data");
    fs::create_dir_all(data.join("closed")).unwrap();
    fs::write(data.join("closed/in.txt"), b"in").unwrap();
    fs::write(data.join("z.txt"), b"z").unwrap();
    let made = std::process::Command::new("mkfifo")
        .arg(data.join("pipe"))
        .status()
        .unwrap();
    assert!(made.success());
    fs::set_permissions(data.join("closed"), fs::Permissions::from_mode(0o000)).unwrap();
    let lines = plan(&c, &cookie, &[&data]);
    fs::set_permissions(data.join("closed"), fs::Permissions::from_mode(0o755)).unwrap();
    let rels: Vec<(&str, Option<&str>)> = lines[1..lines.len() - 1]
        .iter()
        .map(|l| (l["rel"].as_str().unwrap(), l["error"]["code"].as_str()))
        .collect();
    assert_eq!(
        rels,
        vec![
            ("", None),
            ("closed", None),
            ("closed", Some("PERMISSION_DENIED")),
            ("pipe", Some("FAILED")),
            ("z.txt", None),
        ]
    );
    assert_eq!(lines[3]["top"], 0);
    assert_eq!(
        lines[4],
        json!({"top": 0, "rel": "pipe",
               "error": {"code": "FAILED", "message": "not a regular file"}})
    );
    assert_eq!(
        lines.last().unwrap(),
        &json!({"end": true, "files": 1, "bytes": 1})
    );
}

#[cfg(unix)]
#[test]
fn an_unreadable_file_and_a_link_are_not_read() {
    use std::os::unix::fs::PermissionsExt;
    let (c, cookie) = core();
    let f = c.home().join("closed.bin");
    fs::write(&f, b"abc").unwrap();
    fs::set_permissions(&f, fs::Permissions::from_mode(0o000)).unwrap();
    let r = read(&c, &cookie, &f, "0");
    fs::set_permissions(&f, fs::Permissions::from_mode(0o644)).unwrap();
    assert_error(&r, 400, "PERMISSION_DENIED");
    let link = c.home().join("link.bin");
    std::os::unix::fs::symlink(&f, &link).unwrap();
    assert_error(&read(&c, &cookie, &link, "0"), 400, "NOT_A_FILE");
}

fn routes(home: &Path) -> Vec<(&'static str, String, Option<String>)> {
    let keep = home.join("keep.txt");
    let keep_text = keep.to_string_lossy().into_owned();
    vec![
        (
            "POST",
            PLAN.to_string(),
            Some(json!({ "paths": [keep_text] }).to_string()),
        ),
        ("GET", read_path(&keep, "0"), None),
        (
            "POST",
            HASH.to_string(),
            Some(json!({ "path": keep_text }).to_string()),
        ),
        (
            "POST",
            TRASH.to_string(),
            Some(
                json!({"top": home.join("moved.txt").to_string_lossy(), "rel": "",
                       "entry": null, "forever": false})
                .to_string(),
            ),
        ),
    ]
}

#[test]
fn the_transfer_routes_take_a_browser() {
    let (c, cookie) = core();
    let (keep, moved) = (c.home().join("keep.txt"), c.home().join("moved.txt"));
    fs::write(&keep, b"keep").unwrap();
    let bearer = c.bearer();
    let origin = common::origin(&c);
    for (method, path, body) in routes(&c.home()) {
        fs::write(&moved, b"moved").unwrap();
        let r = c.req(
            method,
            &path,
            &[("Authorization", &bearer), ("Origin", &origin), JSON],
            body.as_deref(),
        );
        assert_error(&r, 403, "BROWSER_ONLY");
        let r = c.req(method, &path, &[("Origin", &origin), JSON], body.as_deref());
        assert_eq!(r.status, 401, "{path}: {}", r.body);
        assert!(moved.is_file(), "{path}");
        let r = c.req(
            method,
            &path,
            &[("Authorization", &bearer), VIA, ("Origin", &origin), JSON],
            body.as_deref(),
        );
        assert_eq!(r.status, 200, "{path}: {}", r.body);
    }
    assert!(!moved.exists());
    fs::write(&moved, b"moved").unwrap();
    let r = c.req("POST", "/api/lock", &[("Cookie", &cookie), JSON], None);
    assert_eq!(r.status, 204, "{}", r.body);
    for (method, path, body) in routes(&c.home()) {
        let r = browser(&c, &cookie, method, &path, body.as_deref());
        assert_error(&r, 423, "LOCKED");
    }
    assert_eq!(fs::read(&keep).unwrap(), b"keep");
    assert_eq!(fs::read(&moved).unwrap(), b"moved");
    assert_eq!(rows(&c), 1);
}

fn data_tree(c: &TestCore) -> std::path::PathBuf {
    let top = c.home().join("data");
    for dir in ["a", "b", "c"] {
        fs::create_dir_all(top.join(dir)).unwrap();
    }
    for (rel, text) in [("a/x.txt", "x"), ("a/y.txt", "yy"), ("b/z.txt", "zzz")] {
        fs::write(top.join(rel), text).unwrap();
    }
    top
}

fn trash(c: &TestCore, cookie: &str, top: &Path, rel: &str, entry: Option<&str>) -> Resp {
    post(
        c,
        cookie,
        TRASH,
        &json!({"top": top.to_string_lossy(), "rel": rel, "entry": entry, "forever": false}),
    )
}

fn forever(c: &TestCore, cookie: &str, top: &Path, rel: &str) -> Resp {
    post(
        c,
        cookie,
        TRASH,
        &json!({"top": top.to_string_lossy(), "rel": rel, "entry": null, "forever": true}),
    )
}

fn entry_of(r: &Resp) -> String {
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["entry"]
        .as_str()
        .unwrap_or_else(|| panic!("{}", r.body))
        .to_string()
}

fn listed(c: &TestCore, cookie: &str) -> Vec<Value> {
    let r = browser(c, cookie, "GET", "/api/files/trash", None);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["items"].as_array().unwrap().clone()
}

fn in_trash(c: &TestCore, id: &str) -> std::path::PathBuf {
    c.data_dir().join("trash").join("files").join(id)
}

fn rows(c: &TestCore) -> i64 {
    c.db()
        .query_row("SELECT COUNT(*) FROM trash_items", [], |r| r.get(0))
        .unwrap()
}

fn eventually(what: &str, check: impl FnMut() -> bool) {
    common::machines::eventually(Duration::from_secs(10), what, check);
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

fn assert_trash_event(socket: &mut Socket) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        assert!(Instant::now() < deadline, "no files.trash");
        if next(socket)["type"] == "files.trash" {
            return;
        }
    }
}

#[test]
fn originals_go_file_by_file_into_one_trash_item() {
    let (c, cookie) = core();
    let top = data_tree(&c);
    let mut socket = events(&c);
    let id = entry_of(&trash(&c, &cookie, &top, "a/x.txt", None));
    assert_trash_event(&mut socket);
    let items = listed(&c, &cookie);
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(items[0]["id"], id);
    assert_eq!(items[0]["name"], "data");
    assert_eq!(items[0]["original"], normalized(&c, &top));
    assert_eq!(items[0]["kind"], "dir");
    assert_eq!(items[0]["reason"], "deleted");
    assert_eq!(fs::read(in_trash(&c, &id).join("a/x.txt")).unwrap(), b"x");
    assert!(!top.join("a/x.txt").exists());

    for rel in ["a/y.txt", "b/z.txt"] {
        assert_eq!(entry_of(&trash(&c, &cookie, &top, rel, Some(&id))), id);
        assert_trash_event(&mut socket);
    }
    assert_eq!(listed(&c, &cookie).len(), 1);

    assert_eq!(entry_of(&trash(&c, &cookie, &top, "", Some(&id))), id);
    assert_trash_event(&mut socket);
    assert!(!top.exists());
    for dir in ["a", "b", "c"] {
        assert!(in_trash(&c, &id).join(dir).is_dir(), "{dir}");
    }
    eventually("the size is counted", || {
        listed(&c, &cookie)[0]["size"] == json!(6)
    });
    assert_eq!(listed(&c, &cookie).len(), 1);

    let r = post(
        &c,
        &cookie,
        "/api/files/trash/restore",
        &json!({ "ids": [id] }),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(fs::read(top.join("a/x.txt")).unwrap(), b"x");
    assert_eq!(fs::read(top.join("a/y.txt")).unwrap(), b"yy");
    assert_eq!(fs::read(top.join("b/z.txt")).unwrap(), b"zzz");
    assert!(top.join("c").is_dir());
    assert!(listed(&c, &cookie).is_empty());
}

#[test]
fn a_top_with_a_file_left_is_not_empty() {
    let (c, cookie) = core();
    let top = data_tree(&c);
    let id = entry_of(&trash(&c, &cookie, &top, "a/x.txt", None));
    let r = trash(&c, &cookie, &top, "", Some(&id));
    assert_error(&r, 409, "NOT_EMPTY");
    assert_eq!(fs::read(top.join("a/y.txt")).unwrap(), b"yy");
    assert!(top.join("c").is_dir());
    assert!(!in_trash(&c, &id).join("c").exists());
    let items = listed(&c, &cookie);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["id"], id);
    eventually("the size is counted", || {
        listed(&c, &cookie)[0]["size"] == json!(1)
    });
}

#[test]
fn forever_deletes_without_the_trash() {
    let (c, cookie) = core();
    let top = data_tree(&c);
    let mut socket = events(&c);
    let r = forever(&c, &cookie, &top, "a/x.txt");
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json(), json!({"entry": null}));
    assert_trash_event(&mut socket);
    assert!(!top.join("a/x.txt").exists());
    assert_eq!(rows(&c), 0);

    assert_error(&forever(&c, &cookie, &top, ""), 409, "NOT_EMPTY");
    assert!(top.join("a/y.txt").is_file());
    for rel in ["a/y.txt", "b/z.txt"] {
        assert_eq!(forever(&c, &cookie, &top, rel).status, 200);
    }
    assert_eq!(
        forever(&c, &cookie, &top, "").json(),
        json!({"entry": null})
    );
    assert!(!top.exists());
    assert_eq!(rows(&c), 0);
}

#[cfg(unix)]
#[test]
fn forever_deletes_a_link_not_what_it_points_to() {
    let (c, cookie) = core();
    let target = c.home().join("target.txt");
    fs::write(&target, b"t").unwrap();
    let top = c.home().join("data");
    fs::create_dir(&top).unwrap();
    std::os::unix::fs::symlink(&target, top.join("link")).unwrap();
    assert_eq!(forever(&c, &cookie, &top, "link").status, 200);
    assert!(fs::symlink_metadata(top.join("link")).is_err());
    assert_eq!(fs::read(&target).unwrap(), b"t");
}

#[test]
fn bad_trash_requests() {
    let (c, cookie) = core();
    let top = data_tree(&c);
    for rel in ["a//x.txt", "./a", "a/../b", "..", "/a", "a/"] {
        assert_error(&trash(&c, &cookie, &top, rel, None), 400, "BAD_REQUEST");
    }
    assert_error(
        &trash(&c, &cookie, Path::new("data"), "a/x.txt", None),
        400,
        "BAD_REQUEST",
    );
    for body in [
        json!({"rel": "a/x.txt"}),
        json!({"top": top.to_string_lossy()}),
        json!({"top": top.to_string_lossy(), "rel": "a/x.txt", "entry": 1}),
        json!({"top": top.to_string_lossy(), "rel": "a/x.txt", "forever": "yes"}),
    ] {
        assert_error(&post(&c, &cookie, TRASH, &body), 400, "BAD_REQUEST");
    }
    assert_error(
        &trash(&c, &cookie, &top, "a/gone.txt", None),
        404,
        "ITEM_GONE",
    );
    for f in [false, true] {
        let r = post(
            &c,
            &cookie,
            TRASH,
            &json!({"top": c.data_dir().to_string_lossy(), "rel": "hub.db",
                    "entry": null, "forever": f}),
        );
        assert_error(&r, 403, "PATH_LOCKED");
    }
    assert!(c.data_dir().join("hub.db").is_file());
    assert_eq!(rows(&c), 0);
    assert!(top.join("a/x.txt").is_file());
}
