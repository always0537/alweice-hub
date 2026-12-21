//! The source side of a transfer (PRD-39 I1, I2, I3, I3b) over real HTTP, against a temporary
//! home folder. The home and data folders are on one drive, so the trash is `<data>/trash`.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::Path;
use std::time::UNIX_EPOCH;

use common::machines::browser;
use common::{JSON, Resp, TestCore, sign_in};
use serde_json::{Value, json};

const VIA: (&str, &str) = ("X-Alweice-Via", "browser");
const PLAN: &str = "/api/files/transfer/plan";
const READ: &str = "/api/files/transfer/read";
const HASH: &str = "/api/files/transfer/hash";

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

/// Each transfer route with a body it would take; `home` holds `keep.txt`.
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
    ]
}

#[test]
fn the_transfer_routes_take_a_browser() {
    let (c, cookie) = core();
    fs::write(c.home().join("keep.txt"), b"keep").unwrap();
    let bearer = c.bearer();
    let origin = common::origin(&c);
    for (method, path, body) in routes(&c.home()) {
        let r = c.req(
            method,
            &path,
            &[("Authorization", &bearer), JSON],
            body.as_deref(),
        );
        assert_error(&r, 403, "BROWSER_ONLY");
        let r = c.req(
            method,
            &path,
            &[("Authorization", &bearer), VIA, ("Origin", &origin), JSON],
            body.as_deref(),
        );
        assert_eq!(r.status, 200, "{path}: {}", r.body);
        let r = c.req(method, &path, &[("Origin", &origin), JSON], body.as_deref());
        assert_eq!(r.status, 401, "{path}: {}", r.body);
    }
    let r = c.req("POST", "/api/lock", &[("Cookie", &cookie), JSON], None);
    assert_eq!(r.status, 204, "{}", r.body);
    for (method, path, body) in routes(&c.home()) {
        let r = browser(&c, &cookie, method, &path, body.as_deref());
        assert_error(&r, 423, "LOCKED");
    }
    assert_eq!(fs::read(c.home().join("keep.txt")).unwrap(), b"keep");
}
