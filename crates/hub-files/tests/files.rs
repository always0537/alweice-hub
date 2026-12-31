#![cfg(feature = "testing")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::{JSON, Resp, TestCore, sign_in};
use serde_json::{Value, json};

const VIA: (&str, &str) = ("X-Alweice-Via", "browser");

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

fn file_url(route: &str, path: &Path, more: &str) -> String {
    format!(
        "/api/files/{route}?path={}{more}",
        encode(&path.to_string_lossy())
    )
}

fn file(c: &TestCore, name: &str, bytes: &[u8]) -> PathBuf {
    let path = c.home().join(name);
    fs::write(&path, bytes).unwrap();
    path
}

fn content(c: &TestCore, cookie: &str, path: &Path, more: &str) -> Resp {
    get(c, cookie, &file_url("content", path, more))
}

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
