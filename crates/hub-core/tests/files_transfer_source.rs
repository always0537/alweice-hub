//! The source side of a transfer (PRD-39 I1, I2, I3, I3b) over real HTTP, against a temporary
//! home folder. The home and data folders are on one drive, so the trash is `<data>/trash`.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant, UNIX_EPOCH};

use common::machines::browser;
use common::{JSON, Resp, Socket, TestCore, next, sign_in, try_connect};
use serde_json::{Value, json};

const VIA: (&str, &str) = ("X-Alweice-Via", "browser");
const PLAN: &str = "/api/files/transfer/plan";
const READ: &str = "/api/files/transfer/read";
const HASH: &str = "/api/files/transfer/hash";
const TRASH: &str = "/api/files/transfer/trash";

/// A core with a password, and the cookie of a browser signed in to it.
fn core() -> (TestCore, String) {
    let c = TestCore::start(&[]);
    c.set_password(common::live::PASSWORD);
    let cookie = sign_in(&c);
    (c, cookie)
}

fn post(c: &TestCore, cookie: &str, path: &str, body: &Value) -> Resp {
    browser(c, cookie, "POST", path, Some(&body.to_string()))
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

fn read_path(path: &Path, offset: &str) -> String {
    format!(
        "{READ}?path={}&offset={offset}",
        encode(&path.to_string_lossy())
    )
}

fn read(c: &TestCore, cookie: &str, path: &Path, offset: &str) -> Resp {
    browser(c, cookie, "GET", &read_path(path, offset), None)
}

fn hash(c: &TestCore, cookie: &str, path: &Path) -> Resp {
    post(c, cookie, HASH, &json!({ "path": path.to_string_lossy() }))
}

fn mtime(path: &Path) -> i64 {
    let modified = fs::metadata(path).unwrap().modified().unwrap();
    modified.duration_since(UNIX_EPOCH).unwrap().as_millis() as i64
}

#[cfg(unix)]
fn mode(path: &Path) -> Value {
    use std::os::unix::fs::PermissionsExt;
    json!(fs::metadata(path).unwrap().permissions().mode() & 0o7777)
}

#[cfg(windows)]
fn mode(_: &Path) -> Value {
    Value::Null
}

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

#[test]
fn a_plan_lists_every_item_depth_first() {
    let (c, cookie) = core();
    let data = c.home().join("data");
    fs::create_dir_all(data.join("a")).unwrap();
    fs::create_dir(data.join("empty")).unwrap();
    fs::write(data.join("a/train.log"), [7u8; 100]).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("/nonexistent/x", data.join("a/link")).unwrap();
    let run = c.home().join("run.sh");
    fs::write(&run, b"#!").unwrap();

    let lines = plan(&c, &cookie, &[&data, &run]);
    assert_eq!(
        lines[0],
        json!({"top": [
            {"path": normalized(&c, &data), "name": "data", "kind": "dir", "trash": true},
            {"path": normalized(&c, &run), "name": "run.sh", "kind": "file", "trash": true},
        ]})
    );
    let dir = |rel: &str, at: &Path| json!({"top": 0, "rel": rel, "kind": "dir", "mtime": mtime(at), "mode": mode(at)});
    let log = data.join("a/train.log");
    let mut want = vec![lines[0].clone(), dir("", &data), dir("a", &data.join("a"))];
    #[cfg(unix)]
    want.push(json!({"top": 0, "rel": "a/link", "kind": "link", "target": "/nonexistent/x"}));
    want.extend([
        json!({"top": 0, "rel": "a/train.log", "kind": "file", "size": 100,
               "mtime": mtime(&log), "mode": mode(&log)}),
        dir("empty", &data.join("empty")),
        json!({"top": 1, "rel": "", "kind": "file", "size": 2,
               "mtime": mtime(&run), "mode": mode(&run)}),
    ]);
    let files = if cfg!(unix) { 3 } else { 2 };
    want.push(json!({"end": true, "files": files, "bytes": 102}));
    assert_eq!(lines, want);
}

#[test]
fn a_missing_top_is_an_error_and_the_rest_goes_on() {
    let (c, cookie) = core();
    let gone = c.home().join("gone");
    let here = c.home().join("here.txt");
    fs::write(&here, b"abc").unwrap();
    let lines = plan(&c, &cookie, &[&gone, &here]);
    let tops = lines[0]["top"].as_array().unwrap();
    assert_eq!(tops[0]["path"], normalized(&c, &gone));
    assert_eq!(tops[0]["name"], "gone");
    assert_eq!(tops[0]["error"]["code"], "ITEM_GONE");
    assert!(tops[0].get("kind").is_none() && tops[0].get("trash").is_none());
    assert_eq!(tops[1]["kind"], "file");
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert_eq!(
        (lines[1]["top"].clone(), lines[1]["rel"].clone()),
        (json!(1), json!(""))
    );
    assert_eq!(lines[2], json!({"end": true, "files": 1, "bytes": 3}));
}

#[test]
fn bad_plan_requests() {
    let (c, cookie) = core();
    let many: Vec<String> = (0..1001).map(|i| format!("/x{i}")).collect();
    for body in [
        json!({"paths": ["a/b"]}),
        json!({"paths": many}),
        json!({"paths": "/x"}),
        json!({"paths": [1]}),
        json!({}),
    ] {
        assert_error(&post(&c, &cookie, PLAN, &body), 400, "BAD_REQUEST");
    }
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

#[test]
fn a_plan_of_twelve_thousand_files() {
    let (c, cookie) = core();
    let many = c.home().join("many");
    fs::create_dir(&many).unwrap();
    for i in 0..12_000 {
        fs::write(many.join(format!("{i:05}")), b"").unwrap();
    }
    let lines = plan(&c, &cookie, &[&many]);
    assert_eq!(lines.len(), 1 + 1 + 12_000 + 1);
    assert_eq!(lines[2]["rel"], "00000");
    assert_eq!(lines[12_001]["rel"], "11999");
    assert_eq!(
        lines.last().unwrap(),
        &json!({"end": true, "files": 12_000, "bytes": 0})
    );
}

/// 1 MiB and one byte, with NULs and bytes that are not UTF-8.
fn big_bytes() -> Vec<u8> {
    (0..1024 * 1024 + 1).map(|i| (i % 256) as u8).collect()
}

#[test]
fn a_file_is_read_from_an_offset() {
    let (c, cookie) = core();
    let f = c.home().join("big.bin");
    let want = big_bytes();
    fs::write(&f, &want).unwrap();
    let r = read(&c, &cookie, &f, "0");
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.header("content-length"), Some("1048577"));
    assert_eq!(r.header("x-alweice-size"), Some("1048577"));
    assert_eq!(
        r.header("x-alweice-mtime"),
        Some(mtime(&f).to_string().as_str())
    );
    assert_eq!(r.header("content-type"), Some("application/octet-stream"));
    assert!(r.bytes == want, "the bytes differ");

    let r = read(&c, &cookie, &f, "1000000");
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.header("content-length"), Some("48577"));
    assert_eq!(r.header("x-alweice-size"), Some("1048577"));
    assert!(r.bytes == want[1_000_000..], "the bytes differ");

    let r = read(&c, &cookie, &f, "1048577");
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.header("content-length"), Some("0"));
    assert!(r.bytes.is_empty());
}

#[test]
fn a_file_that_changes_while_it_is_read_is_cut_off() {
    use std::io::{Read, Write};
    // Far more than the sockets hold: the core has not read to the end when it changes.
    const LEN: usize = 64 * 1024 * 1024;
    let (c, cookie) = core();
    let f = c.home().join("big.bin");
    fs::write(&f, vec![1u8; LEN]).unwrap();
    let mut s = std::net::TcpStream::connect(("127.0.0.1", c.port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    write!(
        s,
        "GET {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nCookie: {cookie}\r\nConnection: close\r\n\r\n",
        read_path(&f, "0"),
        c.port
    )
    .unwrap();
    let mut start = [0u8; 4096];
    let n = s.read(&mut start).unwrap();
    let start = String::from_utf8_lossy(&start[..n]).to_ascii_lowercase();
    assert!(start.starts_with("http/1.1 200"), "{start}");
    assert!(start.contains(&format!("content-length: {LEN}")), "{start}");
    let mut file = fs::File::options().write(true).open(&f).unwrap();
    file.write_all(&[2]).unwrap();
    drop(file);
    let mut rest = Vec::new();
    let _ = s.read_to_end(&mut rest);
    let head = start.find("\r\n\r\n").unwrap() + 4;
    let got = n - head + rest.len();
    assert!(got < LEN, "all {got} bytes came");
}

#[test]
fn bad_reads() {
    let (c, cookie) = core();
    let f = c.home().join("a.bin");
    fs::write(&f, b"abc").unwrap();
    assert_error(
        &read(&c, &cookie, &c.home().join("gone"), "0"),
        404,
        "ITEM_GONE",
    );
    assert_error(&read(&c, &cookie, &c.home(), "0"), 400, "NOT_A_FILE");
    assert_error(&read(&c, &cookie, &f, "4"), 416, "RANGE_NOT_SATISFIABLE");
    for offset in ["x", "-1", "", "1.5"] {
        assert_error(&read(&c, &cookie, &f, offset), 400, "BAD_REQUEST");
    }
    let no_offset = format!("{READ}?path={}", encode(&f.to_string_lossy()));
    assert_error(
        &browser(&c, &cookie, "GET", &no_offset, None),
        400,
        "BAD_REQUEST",
    );
    assert_error(
        &browser(
            &c,
            &cookie,
            "GET",
            &format!("{READ}?path=a%2Fb&offset=0"),
            None,
        ),
        400,
        "BAD_REQUEST",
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

#[test]
fn a_file_is_hashed() {
    use sha2::{Digest, Sha256};
    let (c, cookie) = core();
    let f = c.home().join("big.bin");
    let bytes = big_bytes();
    fs::write(&f, &bytes).unwrap();
    let r = hash(&c, &cookie, &f);
    assert_eq!(r.status, 200, "{}", r.body);
    let want: String = Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(
        r.json(),
        json!({"sha256": want, "size": bytes.len(), "mtime": mtime(&f)})
    );
    assert_error(&hash(&c, &cookie, &c.home().join("gone")), 404, "ITEM_GONE");
    assert_error(&hash(&c, &cookie, &c.home()), 400, "NOT_A_FILE");
    assert_error(
        &post(&c, &cookie, HASH, &json!({"path": "a/b"})),
        400,
        "BAD_REQUEST",
    );
    assert_error(&post(&c, &cookie, HASH, &json!({})), 400, "BAD_REQUEST");
}

/// Each transfer route with a body it would take; `home` holds `keep.txt` and `moved.txt`,
/// which the trash route takes.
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

/// `<home>/data` with `a/x.txt`, `a/y.txt`, `b/z.txt` and an empty `c/`.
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

/// The trash item the answer names.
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

/// Waits up to 20 seconds for a `files.trash` event.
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

    // The top closes the item: the folders left, the empty one too, go in with it.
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
fn a_top_goes_in_whole_without_an_item() {
    let (c, cookie) = core();
    let f = c.home().join("f.bin");
    fs::write(&f, b"bin").unwrap();
    let id = entry_of(&trash(&c, &cookie, &f, "", None));
    assert!(!f.exists());
    assert_eq!(fs::read(in_trash(&c, &id)).unwrap(), b"bin");
    let items = listed(&c, &cookie);
    assert_eq!(
        (items[0]["kind"].clone(), items[0]["name"].clone()),
        (json!("file"), json!("f.bin"))
    );

    let top = c.home().join("dirs");
    fs::create_dir_all(top.join("a/b")).unwrap();
    let whole = entry_of(&trash(&c, &cookie, &top, "", None));
    assert!(!top.exists());
    assert!(in_trash(&c, &whole).join("a/b").is_dir());
    assert_eq!(rows(&c), 2);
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
fn an_item_that_is_gone_from_the_trash_is_made_again() {
    let (c, cookie) = core();
    let top = data_tree(&c);
    let missing = "01JF0000000000000000000000";
    let first = entry_of(&trash(&c, &cookie, &top, "a/x.txt", Some(missing)));
    assert_ne!(first, missing);
    let r = post(&c, &cookie, "/api/files/trash/empty", &json!({}));
    assert_eq!(r.status, 200, "{}", r.body);
    let second = entry_of(&trash(&c, &cookie, &top, "a/y.txt", Some(&first)));
    assert_ne!(second, first);
    assert_eq!(
        fs::read(in_trash(&c, &second).join("a/y.txt")).unwrap(),
        b"yy"
    );
    assert_eq!(listed(&c, &cookie).len(), 1);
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
