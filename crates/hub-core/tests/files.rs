//! `/api/files/*` (PRD-37) over real HTTP, against a temporary home folder: who may read, and
//! what each route answers.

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
    let c = TestCore::start(&[]);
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
    ]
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
    let keys: Vec<&String> = entry(&body, "docs").as_object().unwrap().keys().collect();
    assert_eq!(keys.len(), 3, "{keys:?}");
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
