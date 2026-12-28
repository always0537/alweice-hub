//! `/api/files/*` (PRD-37) over real HTTP, against a temporary home folder: who may read, and
//! what each route answers.

#![cfg(feature = "testing")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::{JSON, Resp, TestCore, sign_in};
use serde_json::{Value, json};

const VIA: (&str, &str) = ("X-Alweice-Via", "browser");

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
    let c = common::start();
    c.set_password(common::live::PASSWORD);
    let cookie = sign_in(&c);
    (c, cookie)
}

fn get(c: &TestCore, cookie: &str, path: &str) -> Resp {
    c.req("GET", path, &[("Cookie", cookie)], None)
}

fn list_url(path: &Path, more: &str) -> String {
    format!(
        "/api/files/list?path={}{more}",
        encode(&path.to_string_lossy())
    )
}

fn list(c: &TestCore, cookie: &str, path: &Path, more: &str) -> Resp {
    get(c, cookie, &list_url(path, more))
}

/// `path` as the core spells it.
fn normalized(c: &TestCore, path: &Path) -> String {
    hub_platform::normalize_dir(&path.to_string_lossy(), &c.home())
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

fn mtime_of(path: &Path) -> i64 {
    let modified = fs::metadata(path).unwrap().modified().unwrap();
    let since = modified.duration_since(std::time::UNIX_EPOCH).unwrap();
    i64::try_from(since.as_millis()).unwrap()
}

fn names(body: &Value) -> Vec<String> {
    body["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap().to_string())
        .collect()
}

fn entry<'a>(body: &'a Value, name: &str) -> &'a Value {
    body["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["name"] == name)
        .unwrap_or_else(|| panic!("no {name} in {body}"))
}

fn assert_no_store(r: &Resp, what: &str) {
    assert_eq!(r.all("cache-control"), ["no-store"], "{what}");
}

/// `home/<name>`, made with these files and folders in it.
fn folder(c: &TestCore, name: &str, files: &[&str], dirs: &[&str]) -> PathBuf {
    let dir = c.home().join(name);
    fs::create_dir_all(&dir).unwrap();
    for f in files {
        fs::write(dir.join(f), b"x").unwrap();
    }
    for d in dirs {
        fs::create_dir_all(dir.join(d)).unwrap();
    }
    dir
}

/// One request to each route that reads files, as `(what, method, path, body)`.
fn read_routes(c: &TestCore) -> Vec<(&'static str, &'static str, String, Option<String>)> {
    let dir = folder(c, "routes", &["a.txt"], &[]);
    let file = dir.join("a.txt").to_string_lossy().into_owned();
    vec![
        ("list", "GET", list_url(&dir, ""), None),
        (
            "stat",
            "POST",
            "/api/files/stat".to_string(),
            Some(json!({ "paths": [file] }).to_string()),
        ),
        (
            "content",
            "GET",
            file_url("content", &dir.join("a.txt"), ""),
            None,
        ),
        ("raw", "GET", file_url("raw", &dir.join("a.txt"), ""), None),
    ]
}

/// `/api/files/<route>?path=<path><more>`.
fn file_url(route: &str, path: &Path, more: &str) -> String {
    format!(
        "/api/files/{route}?path={}{more}",
        encode(&path.to_string_lossy())
    )
}

/// `home/<name>` holding `bytes`.
fn file(c: &TestCore, name: &str, bytes: &[u8]) -> PathBuf {
    let path = c.home().join(name);
    fs::write(&path, bytes).unwrap();
    path
}

fn content(c: &TestCore, cookie: &str, path: &Path, more: &str) -> Resp {
    get(c, cookie, &file_url("content", path, more))
}

fn stat(c: &TestCore, cookie: &str, body: &str) -> Resp {
    c.req(
        "POST",
        "/api/files/stat",
        &[("Cookie", cookie), JSON],
        Some(body),
    )
}

// ---- GET /api/files/list ----

#[test]
fn a_folder_lists_folders_first_in_natural_order() {
    let (c, cookie) = core();
    let dir = folder(
        &c,
        "proj",
        &["file10", "file2", "Alpha", "beta", ".env"],
        &["docs", "Beta2", "lib10", "lib9"],
    );
    let r = list(&c, &cookie, &dir, "");
    assert_eq!(r.status, 200, "{}", r.body);
    let body = r.json();
    assert_eq!(
        names(&body),
        [
            "Beta2", "docs", "lib9", "lib10", ".env", "Alpha", "beta", "file2", "file10"
        ]
    );
    assert_eq!(entry(&body, "docs")["kind"], "dir");
    assert_eq!(entry(&body, "file2")["kind"], "file");
    assert_eq!(body["path"], normalized(&c, &dir));
    assert_eq!(body["parent"], normalized(&c, &c.home()));
    assert_eq!(body["total"], 9);
    assert_eq!(body["offset"], 0);
    assert_eq!(body["mtime"], mtime_of(&dir));
    let roots: Vec<String> = hub_platform::fs_roots()
        .iter()
        .map(|r| r.to_string_lossy().into_owned())
        .collect();
    assert_eq!(body["roots"], json!(roots));
    let mut keys: Vec<&str> = entry(&body, "docs")
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(keys, ["hidden", "inside", "kind", "lock", "name"]);
}

#[test]
fn names_with_a_leading_dot_are_hidden() {
    let (c, cookie) = core();
    let dir = folder(&c, "h", &[".env", "plain.txt"], &[".git", "src"]);
    let body = list(&c, &cookie, &dir, "").json();
    assert_eq!(entry(&body, ".env")["hidden"], true);
    assert_eq!(entry(&body, ".git")["hidden"], true);
    assert_eq!(entry(&body, "plain.txt")["hidden"], false);
    assert_eq!(entry(&body, "src")["hidden"], false);
}

#[cfg(windows)]
#[test]
fn the_windows_hidden_attribute_hides_an_item() {
    let (c, cookie) = core();
    let dir = folder(&c, "h", &["secret.txt", "open.txt"], &[]);
    let status = std::process::Command::new("attrib")
        .arg("+h")
        .arg(dir.join("secret.txt"))
        .status()
        .unwrap();
    assert!(status.success());
    let body = list(&c, &cookie, &dir, "").json();
    assert_eq!(entry(&body, "secret.txt")["hidden"], true);
    assert_eq!(entry(&body, "open.txt")["hidden"], false);
}

#[cfg(unix)]
#[test]
fn a_link_is_the_kind_it_points_to() {
    let (c, cookie) = core();
    let dir = folder(&c, "links", &[], &["real"]);
    std::os::unix::fs::symlink(dir.join("real"), dir.join("to-dir")).unwrap();
    std::os::unix::fs::symlink(dir.join("nothing"), dir.join("broken")).unwrap();
    let body = list(&c, &cookie, &dir, "").json();
    assert_eq!(entry(&body, "to-dir")["kind"], "dir");
    assert_eq!(entry(&body, "broken")["kind"], "file");
}

#[test]
fn a_big_folder_comes_in_pages() {
    let (c, cookie) = core();
    let dir = c.home().join("big");
    fs::create_dir_all(&dir).unwrap();
    let all: Vec<String> = (0..2500).map(|i| format!("f{i}")).collect();
    for name in &all {
        fs::write(dir.join(name), b"").unwrap();
    }
    let first = list(&c, &cookie, &dir, "").json();
    assert_eq!(first["entries"].as_array().unwrap().len(), 2000);
    assert_eq!(first["total"], 2500);
    assert_eq!(first["offset"], 0);
    let second = list(&c, &cookie, &dir, "&offset=2000").json();
    assert_eq!(second["entries"].as_array().unwrap().len(), 500);
    assert_eq!(second["total"], 2500);
    assert_eq!(second["offset"], 2000);
    assert_eq!(first["mtime"], second["mtime"]);
    let mut joined = names(&first);
    joined.extend(names(&second));
    assert_eq!(joined, all);

    let r = list(&c, &cookie, &dir, "&offset=10&limit=3");
    assert_eq!(names(&r.json()), ["f10", "f11", "f12"]);
    let past = list(&c, &cookie, &dir, "&offset=3000").json();
    assert_eq!(past["entries"], json!([]));
    assert_eq!(past["total"], 2500);
}

#[test]
fn a_page_holds_at_most_5000() {
    let (c, cookie) = core();
    let dir = c.home().join("huge");
    fs::create_dir_all(&dir).unwrap();
    for i in 0..5001 {
        fs::write(dir.join(format!("f{i}")), b"").unwrap();
    }
    let body = list(&c, &cookie, &dir, "&limit=6000").json();
    assert_eq!(body["entries"].as_array().unwrap().len(), 5000);
    assert_eq!(body["total"], 5001);
}

#[test]
fn the_home_folder_and_a_root() {
    let (c, cookie) = core();
    let r = get(&c, &cookie, "/api/files/list?path=~");
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["path"], normalized(&c, &c.home()));
    let root = hub_platform::fs_roots().remove(0);
    let body = list(&c, &cookie, &root, "").json();
    assert_eq!(body["path"], root.to_string_lossy().as_ref());
    assert_eq!(body["parent"], Value::Null);
}

#[test]
fn listing_errors() {
    let (c, cookie) = core();
    let dir = folder(&c, "e", &["file.txt"], &[]);
    let cases = [
        (list_url(&dir.join("missing"), ""), 404, "DIR_NOT_FOUND"),
        (list_url(&dir.join("file.txt"), ""), 400, "NOT_A_DIR"),
        (
            "/api/files/list?path=rel%2Fx".to_string(),
            400,
            "DIR_NOT_ABSOLUTE",
        ),
        ("/api/files/list?path=".to_string(), 400, "DIR_NOT_ABSOLUTE"),
        ("/api/files/list".to_string(), 400, "DIR_NOT_ABSOLUTE"),
        (list_url(&dir, "&offset=-1"), 400, "BAD_REQUEST"),
        (list_url(&dir, "&offset=abc"), 400, "BAD_REQUEST"),
        (list_url(&dir, "&offset="), 400, "BAD_REQUEST"),
        (list_url(&dir, "&limit=1.5"), 400, "BAD_REQUEST"),
        (list_url(&dir, "&limit=-5"), 400, "BAD_REQUEST"),
    ];
    for (url, status, code) in cases {
        let r = get(&c, &cookie, &url);
        assert_eq!(r.status, status, "{url}: {}", r.body);
        assert_eq!(r.code(), code, "{url}");
        assert_no_store(&r, &url);
    }
}

#[cfg(unix)]
#[test]
fn a_folder_nobody_may_open_is_unreadable() {
    use std::os::unix::fs::PermissionsExt;
    let (c, cookie) = core();
    let dir = folder(&c, "closed", &["a"], &[]);
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o000)).unwrap();
    let r = list(&c, &cookie, &dir, "");
    // Put back first, or the temporary folder cannot be removed.
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(r.status, 400, "{}", r.body);
    assert_eq!(r.code(), "DIR_UNREADABLE");
}

// ---- who may read ----

#[test]
fn only_a_browser_or_a_hub_forwarding_one_may_list() {
    let (c, cookie) = core();
    let dir = folder(&c, "who", &["a"], &[]);
    let url = list_url(&dir, "");
    let bearer = c.bearer();
    let r = c.req("GET", &url, &[("Cookie", &cookie)], None);
    assert_eq!(r.status, 200, "{}", r.body);
    let r = c.req("GET", &url, &[("Authorization", &bearer), VIA], None);
    assert_eq!(r.status, 200, "{}", r.body);
    for (what, headers) in [
        ("no marker", vec![("Authorization", bearer.as_str())]),
        (
            "another marker",
            vec![
                ("Authorization", bearer.as_str()),
                ("X-Alweice-Via", "other"),
            ],
        ),
        (
            "another case",
            vec![
                ("Authorization", bearer.as_str()),
                ("X-Alweice-Via", "Browser"),
            ],
        ),
        (
            "two markers",
            vec![("Authorization", bearer.as_str()), VIA, VIA],
        ),
    ] {
        let r = c.req("GET", &url, &headers, None);
        assert_eq!(r.status, 403, "{what}: {}", r.body);
        assert_eq!(r.code(), "BROWSER_ONLY", "{what}");
        assert_no_store(&r, what);
    }
    let r = c.req("GET", &url, &[], None);
    assert_eq!(r.status, 401, "{}", r.body);
    assert_eq!(r.code(), "UNAUTHORIZED");

    let r = c.req(
        "POST",
        "/api/lock",
        &[("Cookie", &cookie), JSON],
        Some("{}"),
    );
    assert_eq!(r.status, 204, "{}", r.body);
    let r = c.req("GET", &url, &[("Cookie", &cookie)], None);
    assert_eq!(r.status, 423, "{}", r.body);
    assert_eq!(r.code(), "LOCKED");
}

#[test]
fn every_read_route_takes_a_browser() {
    let (c, _) = core();
    let bearer = c.bearer();
    for (what, method, path, body) in read_routes(&c) {
        let mut headers = vec![("Authorization", bearer.as_str())];
        if body.is_some() {
            headers.push(JSON);
        }
        let r = c.req(method, &path, &headers, body.as_deref());
        assert_eq!(r.status, 403, "{what}: {}", r.body);
        assert_eq!(r.code(), "BROWSER_ONLY", "{what}");
        headers.push(VIA);
        let r = c.req(method, &path, &headers, body.as_deref());
        assert_ne!(r.status, 403, "{what}: {}", r.body);
    }
}

#[test]
fn no_answer_is_kept_in_a_cache() {
    let (c, cookie) = core();
    for (what, method, path, body) in read_routes(&c) {
        let mut headers = vec![("Cookie", cookie.as_str())];
        if body.is_some() {
            headers.push(JSON);
        }
        let r = c.req(method, &path, &headers, body.as_deref());
        assert!(r.status < 300, "{what}: {} {}", r.status, r.body);
        assert_no_store(&r, what);
    }
}

// ---- POST /api/files/stat ----

#[test]
fn stat_says_what_each_path_is_in_order() {
    let (c, cookie) = core();
    let dir = folder(&c, "s", &["a.txt"], &["sub"]);
    fs::write(dir.join("a.txt"), b"hello").unwrap();
    let file = dir.join("a.txt");
    let sub = dir.join("sub");
    let gone = dir.join("gone");
    fs::write(c.home().join("top.txt"), b"x").unwrap();
    let body = json!({ "paths": [
        file.to_string_lossy(),
        sub.to_string_lossy(),
        gone.to_string_lossy(),
        "rel/x",
        "~/top.txt",
    ]})
    .to_string();
    let r = stat(&c, &cookie, &body);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_no_store(&r, "stat");
    assert_eq!(
        r.json(),
        json!({ "items": [
            {"path": normalized(&c, &file), "kind": "file", "size": 5, "mtime": mtime_of(&file)},
            {"path": normalized(&c, &sub), "kind": "dir", "mtime": mtime_of(&sub)},
            {"path": normalized(&c, &gone), "kind": "missing"},
            {"path": "rel/x", "kind": "missing"},
            {"path": normalized(&c, &c.home().join("top.txt")), "kind": "file", "size": 1,
             "mtime": mtime_of(&c.home().join("top.txt"))},
        ]})
    );
}

#[test]
fn stat_refuses_a_bad_body() {
    let (c, cookie) = core();
    let many: Vec<String> = (0..201).map(|i| format!("/p{i}")).collect();
    let long: Vec<String> = (0..200)
        .map(|i| format!("/{i}{}", "x".repeat(300)))
        .collect();
    let long = json!({ "paths": long }).to_string();
    assert!(
        long.len() > 48 * 1024 && long.len() < 64 * 1024,
        "{}",
        long.len()
    );
    let cases = [
        ("201 paths", json!({ "paths": many }).to_string()),
        ("not a list", json!({ "paths": "/x" }).to_string()),
        ("not strings", json!({ "paths": ["/x", 1] }).to_string()),
        ("no paths", json!({}).to_string()),
        ("not an object", json!(["/x"]).to_string()),
        ("not JSON", "paths".to_string()),
        ("over 48 KiB", long),
    ];
    for (what, body) in cases {
        let r = stat(&c, &cookie, &body);
        assert_eq!(r.status, 400, "{what}: {}", r.body);
        assert_eq!(r.code(), "BAD_REQUEST", "{what}");
        assert_no_store(&r, what);
    }
    let r = stat(&c, &cookie, r#"{"paths":[]}"#);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json(), json!({ "items": [] }));
}

#[test]
fn a_probe_leaves_network_paths_alone() {
    let (c, cookie) = core();
    let body = json!({ "paths": ["//server/share/x"], "probe": true }).to_string();
    let r = stat(&c, &cookie, &body);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["items"][0]["kind"], "missing");
}

// ---- GET /api/files/content ----

#[test]
fn the_first_piece_says_the_size_kind_and_encoding() {
    let (c, cookie) = core();
    let text = "héllo wörld\n".as_bytes();
    let path = file(&c, "u.txt", text);
    let r = content(&c, &cookie, &path, "");
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.bytes, text);
    assert_eq!(r.header("content-type"), Some("application/octet-stream"));
    assert_eq!(
        r.header("x-file-size"),
        Some(text.len().to_string().as_str())
    );
    assert_eq!(
        r.header("x-file-mtime"),
        Some(mtime_of(&path).to_string().as_str())
    );
    assert_eq!(r.header("x-file-kind"), Some("text"));
    assert_eq!(r.header("x-file-encoding"), Some("utf-8"));
    assert_no_store(&r, "content");

    let ascii = file(&c, "a.txt", b"plain");
    let r = content(&c, &cookie, &ascii, "");
    assert_eq!(r.header("x-file-encoding"), Some("utf-8"));
}

#[test]
fn utf16_with_its_mark_is_text() {
    let (c, cookie) = core();
    let mut bytes = vec![0xFF, 0xFE];
    for unit in "hi there".encode_utf16() {
        bytes.extend(unit.to_le_bytes());
    }
    let path = file(&c, "w.txt", &bytes);
    let r = content(&c, &cookie, &path, "");
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.bytes, bytes);
    assert_eq!(r.header("x-file-kind"), Some("text"));
    assert_eq!(r.header("x-file-encoding"), Some("utf-16le"));
}

#[test]
fn binary_and_empty_files() {
    let (c, cookie) = core();
    let path = file(&c, "b.bin", b"\x89PNG\0\x01\xFF");
    let r = content(&c, &cookie, &path, "");
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.header("x-file-kind"), Some("binary"));
    assert_eq!(r.header("x-file-encoding"), None);
    assert_eq!(r.bytes, b"\x89PNG\0\x01\xFF");

    let empty = file(&c, "empty.txt", b"");
    let r = content(&c, &cookie, &empty, "");
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.header("x-file-size"), Some("0"));
    assert_eq!(r.header("x-file-kind"), Some("text"));
    assert!(r.bytes.is_empty());
}

#[test]
fn a_big_file_comes_in_pieces_of_1_mib() {
    let (c, cookie) = core();
    const MIB: usize = 1024 * 1024;
    let bytes: Vec<u8> = (0..3 * MIB).map(|i| (i % 251) as u8).collect();
    let path = file(&c, "big.bin", &bytes);
    let mut joined = Vec::new();
    for (i, more) in ["", "&offset=1048576&length=5000000", "&offset=2097152"]
        .iter()
        .enumerate()
    {
        let r = content(&c, &cookie, &path, more);
        assert_eq!(r.status, 200, "{more}: {}", r.body);
        assert_eq!(r.bytes.len(), MIB, "{more}");
        assert_eq!(
            r.header("x-file-size"),
            Some((3 * MIB).to_string().as_str())
        );
        if i > 0 {
            assert_eq!(r.header("x-file-kind"), None, "{more}");
            assert_eq!(r.header("x-file-encoding"), None, "{more}");
        }
        joined.extend(r.bytes);
    }
    assert_eq!(joined, bytes);
    let r = content(&c, &cookie, &path, "&offset=10&length=5");
    assert_eq!(r.bytes, &bytes[10..15]);
    for more in ["&offset=3145728", "&offset=9999999"] {
        let r = content(&c, &cookie, &path, more);
        assert_eq!(r.status, 200, "{more}: {}", r.body);
        assert!(r.bytes.is_empty(), "{more}");
    }
}

/// The errors `content` and `raw` both answer.
fn reading_errors(route: &str) {
    let (c, cookie) = core();
    let dir = folder(&c, "e", &[], &["sub"]);
    let cases = [
        (
            file_url(route, &dir.join("missing.txt"), ""),
            404,
            "FILE_NOT_FOUND",
        ),
        (file_url(route, &dir.join("sub"), ""), 400, "NOT_A_FILE"),
        (
            format!("/api/files/{route}?path=rel%2Fx"),
            400,
            "DIR_NOT_ABSOLUTE",
        ),
        (format!("/api/files/{route}"), 400, "DIR_NOT_ABSOLUTE"),
    ];
    for (url, status, code) in cases {
        let r = get(&c, &cookie, &url);
        assert_eq!(r.status, status, "{url}: {}", r.body);
        assert_eq!(r.code(), code, "{url}");
        assert_no_store(&r, &url);
    }
}

#[test]
fn content_errors() {
    reading_errors("content");
    let (c, cookie) = core();
    let path = file(&c, "x.txt", b"x");
    for more in ["&offset=-1", "&length=abc"] {
        let r = content(&c, &cookie, &path, more);
        assert_eq!(r.status, 400, "{more}: {}", r.body);
        assert_eq!(r.code(), "BAD_REQUEST", "{more}");
    }
}

#[test]
fn raw_errors() {
    reading_errors("raw");
}

/// FIFOs, `/dev/null` and a file nobody may read, for `content` and `raw`.
#[cfg(unix)]
fn special_files(route: &str) {
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, Instant};
    let (c, cookie) = core();
    let fifo = c.home().join("pipe");
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap();
    assert!(made.success());
    for path in [fifo.as_path(), Path::new("/dev/null")] {
        let started = Instant::now();
        let r = get(&c, &cookie, &file_url(route, path, ""));
        assert!(started.elapsed() < Duration::from_secs(5), "{path:?}");
        assert_eq!(r.status, 400, "{path:?}: {}", r.body);
        assert_eq!(r.code(), "NOT_A_FILE", "{path:?}");
    }
    let closed = file(&c, "closed.txt", b"secret");
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).unwrap();
    let r = get(&c, &cookie, &file_url(route, &closed, ""));
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(r.status, 400, "{}", r.body);
    assert_eq!(r.code(), "FILE_UNREADABLE");
}

#[cfg(unix)]
#[test]
fn content_refuses_what_is_not_a_regular_file() {
    special_files("content");
}

#[cfg(unix)]
#[test]
fn raw_refuses_what_is_not_a_regular_file() {
    special_files("raw");
}

// ---- GET /api/files/raw ----

#[test]
fn raw_sends_the_bytes_as_they_are() {
    let (c, cookie) = core();
    let bytes = b"\x00\xFF\xFEnot utf-8 \xC3\x28 end".to_vec();
    let path = file(&c, "data.unknownext", &bytes);
    let r = get(&c, &cookie, &file_url("raw", &path, ""));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.bytes, bytes);
    assert_eq!(
        r.header("content-length"),
        Some(bytes.len().to_string().as_str())
    );
    assert_eq!(r.header("content-type"), Some("application/octet-stream"));
    assert_eq!(r.header("x-content-type-options"), Some("nosniff"));
    let host = format!("127.0.0.1:{}", c.port);
    assert_eq!(
        r.all("content-security-policy"),
        [format!(
            "sandbox; default-src 'none'; img-src http://{host} https://{host} data:; \
             style-src 'unsafe-inline'"
        )]
    );
    assert_no_store(&r, "raw");
}

#[test]
fn raw_is_typed_by_its_extension() {
    let (c, cookie) = core();
    for (name, expected) in [
        ("a.png", "image/png"),
        ("a.svg", "image/svg+xml"),
        ("a.html", "text/html"),
        ("a.unknownext", "application/octet-stream"),
    ] {
        let path = file(&c, name, b"x");
        let r = get(&c, &cookie, &file_url("raw", &path, ""));
        assert_eq!(r.status, 200, "{name}: {}", r.body);
        assert_eq!(r.header("content-type"), Some(expected), "{name}");
    }
}

#[test]
fn raw_ignores_query_parameters_it_does_not_know() {
    // The web app gives a picture a new address each time its file changes (`&v=`), and each
    // time it tries again (`&r=`), so that the browser loads it again.
    let (c, cookie) = core();
    let bytes = b"\x89PNG not really".to_vec();
    let path = file(&c, "a.png", &bytes);
    let r = get(&c, &cookie, &file_url("raw", &path, "&v=3&r=1"));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.bytes, bytes);
}

// ---- POST /api/files/link, /api/files/link/resolve ----

fn post(c: &TestCore, cookie: &str, path: &str, body: &Value) -> Resp {
    c.req(
        "POST",
        path,
        &[("Cookie", cookie), JSON],
        Some(&body.to_string()),
    )
}

fn make_link(c: &TestCore, cookie: &str, machine: &str, path: &str) -> String {
    let r = post(
        c,
        cookie,
        "/api/files/link",
        &json!({ "machine": machine, "path": path }),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    assert_no_store(&r, "link");
    r.json()["code"].as_str().unwrap().to_string()
}

fn resolve(c: &TestCore, cookie: &str, code: &str) -> Resp {
    post(
        c,
        cookie,
        "/api/files/link/resolve",
        &json!({ "code": code }),
    )
}

#[test]
fn a_link_holds_its_machine_and_path() {
    let (c, cookie) = core();
    let code = make_link(&c, &cookie, "89", "/home/wc/plan.md");
    assert!(
        code.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
        "{code}"
    );
    assert_ne!(make_link(&c, &cookie, "89", "/home/wc/plan.md"), code);
    let r = resolve(&c, &cookie, &code);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(
        r.json(),
        json!({ "machine": "89", "path": "/home/wc/plan.md" })
    );
}

#[test]
fn a_changed_or_foreign_link_is_gone() {
    let (c, cookie) = core();
    let code = make_link(&c, &cookie, "local", "C:\\w\\a.ts");
    let mut changed: Vec<char> = code.chars().collect();
    let mid = changed.len() / 2;
    changed[mid] = if changed[mid] == 'A' { 'B' } else { 'A' };
    let changed: String = changed.into_iter().collect();
    for bad in [changed.as_str(), "not base64!", "abc", ""] {
        let r = resolve(&c, &cookie, bad);
        assert_eq!(r.status, 404, "{bad}: {}", r.body);
        assert_eq!(r.code(), "LINK_GONE", "{bad}");
        assert_eq!(r.json()["error"]["message"], "This link no longer works.");
    }
}

#[test]
fn a_link_outlives_a_restart_but_not_its_key() {
    let (mut c, _) = core();
    let cookie = sign_in(&c);
    let code = make_link(&c, &cookie, "m1", "/x");
    c.restart();
    let cookie = sign_in(&c);
    let r = resolve(&c, &cookie, &code);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json(), json!({ "machine": "m1", "path": "/x" }));

    fs::remove_file(c.data_dir().join("url-key")).unwrap();
    c.restart();
    let cookie = sign_in(&c);
    let r = resolve(&c, &cookie, &code);
    assert_eq!(r.status, 404, "{}", r.body);
    assert_eq!(r.code(), "LINK_GONE");
}

#[test]
fn the_key_is_32_private_bytes() {
    let (c, cookie) = core();
    let key = c.data_dir().join("url-key");
    assert!(!key.exists());
    make_link(&c, &cookie, "local", "/x");
    assert_eq!(fs::read(&key).unwrap().len(), 32);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&key).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[test]
fn links_are_for_a_signed_in_browser_only() {
    let (c, cookie) = core();
    let bearer = c.bearer();
    let link = json!({ "machine": "local", "path": "/x" }).to_string();
    let code = json!({ "code": make_link(&c, &cookie, "local", "/x") }).to_string();
    for (path, body) in [
        ("/api/files/link", &link),
        ("/api/files/link/resolve", &code),
    ] {
        for headers in [
            vec![("Authorization", bearer.as_str()), JSON],
            vec![("Authorization", bearer.as_str()), JSON, VIA],
        ] {
            let r = c.req("POST", path, &headers, Some(body));
            assert_eq!(r.status, 403, "{path}: {}", r.body);
            assert_eq!(r.code(), "BROWSER_ONLY", "{path}");
        }
    }
    for (path, body) in [
        ("/api/files/link", json!({ "machine": "local" })),
        ("/api/files/link", json!({ "path": "/x" })),
        ("/api/files/link", json!({ "machine": 1, "path": "/x" })),
        (
            "/api/files/link",
            json!({ "machine": "local", "path": null }),
        ),
        ("/api/files/link/resolve", json!({})),
        ("/api/files/link/resolve", json!({ "code": 5 })),
        ("/api/files/link/resolve", json!(["code"])),
    ] {
        let r = post(&c, &cookie, path, &body);
        assert_eq!(r.status, 400, "{path} {body}: {}", r.body);
        assert_eq!(r.code(), "BAD_REQUEST", "{path} {body}");
    }
}

#[test]
fn the_files_of_a_save_are_not_listed() {
    let (c, cookie) = core();
    let id = "0123456789abcdef0123456789abcdef";
    let left_out = format!(".a.txt.alweice-edit-{id}");
    let listed = [
        "a.txt".to_string(),
        format!("a.txt.alweice-edit-{id}"),
        format!(".a.txt.alweice-edit-{}", &id[1..]),
        format!(".a.txt.alweice-edit-{id}0"),
        format!(".a.txt.alweice-edit-{}g", &id[1..]),
        format!("a.txt.alweice-backup-{id}"),
    ];
    let mut files: Vec<&str> = listed.iter().map(String::as_str).collect();
    files.push(&left_out);
    let dir = folder(&c, "saving", &files, &[]);
    let body = list(&c, &cookie, &dir, "").json();
    let mut shown = names(&body);
    shown.sort();
    let mut want = listed.to_vec();
    want.sort();
    assert_eq!(shown, want);
    assert_eq!(body["total"], json!(listed.len()));
}
