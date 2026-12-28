//! Editing a text file (PRD-40) of another machine, through the forward. The other tests of `GET`
//! and `PUT /api/files/edit` are in hub-files.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::machines::{connect_route, connect_to, route_to};
use common::remote::{Answer, fake_remote, ok_remote};
use common::{Resp, TestCore, sign_in};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// A core with a password, and the cookie of a browser signed in to it.
fn core() -> (TestCore, String) {
    let c = TestCore::start(&[]);
    c.set_password(common::live::PASSWORD);
    let cookie = sign_in(&c);
    (c, cookie)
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

fn edit_url(path: &Path, more: &str) -> String {
    format!(
        "/api/files/edit?path={}{more}",
        encode(&path.to_string_lossy())
    )
}

fn hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn mtime_of(path: &Path) -> i64 {
    let modified = fs::metadata(path).unwrap().modified().unwrap();
    let since = modified.duration_since(std::time::UNIX_EPOCH).unwrap();
    i64::try_from(since.as_millis()).unwrap()
}

/// `home/work/<name>` with `bytes`, in a folder of its own.
fn file(c: &TestCore, name: &str, bytes: &[u8]) -> PathBuf {
    let dir = c.home().join("work");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    fs::write(&path, bytes).unwrap();
    path
}

/// Sends `body` to `url` as the web app does, with the header line `auth`.
fn put_at(port: u16, auth: &str, url: &str, body: &[u8]) -> Resp {
    let head = format!(
        "PUT {url} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\n\
         X-Alweice-Upload: 1\r\nContent-Type: application/octet-stream\r\nConnection: close\r\n\
         {auth}\r\nContent-Length: {}\r\n\r\n",
        body.len(),
    );
    common::raw(port, &[head.as_bytes(), body].concat())
}

fn put_as(c: &TestCore, auth: &str, url: &str, body: &[u8]) -> Resp {
    put_at(c.port, auth, url, body)
}

fn put(c: &TestCore, cookie: &str, url: &str, body: &[u8]) -> Resp {
    put_as(c, &format!("Cookie: {cookie}"), url, body)
}

const EDIT: &str = "/api/files/edit";
const REMOTE_EDIT: &str = "/api/machines/m1/api/files/edit";

#[test]
fn a_save_is_streamed_to_a_remote() {
    let (a, cookie) = core();
    let remote = ok_remote(&a);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    let body = vec![b'x'; 200 * 1024];
    let r = put(&a, &cookie, REMOTE_EDIT, &body);
    assert_eq!(r.status, 200, "{}", r.body);
    let seen = remote.seen_at(EDIT);
    assert_eq!(seen.len(), 1, "{seen:?}");
    let seen = &seen[0];
    assert_eq!(seen.method, "PUT");
    assert!(seen.body.as_bytes() == body.as_slice());
    assert_eq!(seen.header("content-length"), Some("204800"));
    assert_eq!(seen.header("transfer-encoding"), None);
    assert_eq!(seen.header("x-alweice-via"), Some("browser"));
    assert_eq!(seen.header("x-alweice-upload"), Some("1"));
    assert_eq!(seen.header("cookie"), None);
    assert_eq!(seen.header("origin"), None);
}

#[test]
fn a_refused_save_is_not_sent_again() {
    let (a, cookie) = core();
    let remote = fake_remote(
        &a,
        Arc::new(|seen, _| {
            if seen.path == EDIT {
                Answer::json(
                    401,
                    r#"{"error":{"code":"UNAUTHORIZED","message":"Sign in first."}}"#,
                )
            } else {
                Answer::json(200, "{}")
            }
        }),
    );
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    a.machines()
        .set_token_for_test(&"m1".to_string(), "new-token");
    let r = put(&a, &cookie, REMOTE_EDIT, b"{}");
    assert_error(&r, 424, "MACHINE_UNREACHABLE");
    assert_eq!(remote.seen_at(EDIT).len(), 1);
}

#[test]
fn this_cores_token_never_saves_on_a_remote() {
    let (a, _) = core();
    let remote = ok_remote(&a);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    let bearer = format!("Authorization: {}", a.bearer());
    for auth in [
        bearer.clone(),
        format!("{bearer}\r\nX-Alweice-Via: browser"),
    ] {
        let r = put_as(&a, &auth, REMOTE_EDIT, b"{}");
        assert_error(&r, 403, "BROWSER_ONLY");
    }
    assert!(remote.seen_at(EDIT).is_empty());
}

/// Length and 32-bit FNV-1a of `text` in UTF-16 units, as the web app counts them.
fn check(text: &str) -> Value {
    let sum = text.encode_utf16().fold(2_166_136_261u32, |h, unit| {
        (h ^ u32::from(unit)).wrapping_mul(16_777_619)
    });
    json!({"length": text.encode_utf16().count(), "sum": sum})
}

/// `text` with `changes`, all of them ASCII positions in order.
fn with_changes(text: &str, changes: &[(usize, usize, &str)]) -> String {
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut out = Vec::new();
    let mut at = 0;
    for (from, to, insert) in changes {
        out.extend_from_slice(&units[at..*from]);
        out.extend(insert.encode_utf16());
        at = *to;
    }
    out.extend_from_slice(&units[at..]);
    String::from_utf16(&out).unwrap()
}

/// The save the web app sends for `changes` to a UTF-8 file with LF that holds `bytes`, which
/// read as `text`.
fn edits(path: &Path, bytes: &[u8], text: &str, changes: &[(usize, usize, &str)]) -> Value {
    let listed: Vec<Value> = changes
        .iter()
        .map(|(from, to, insert)| json!({"from": from, "to": to, "insert": insert}))
        .collect();
    json!({
        "path": path.to_string_lossy(),
        "base": hash(bytes),
        "encoding": "utf-8",
        "eol": "lf",
        "changes": listed,
        "check": check(&with_changes(text, changes)),
    })
}

/// The answer is `200` with what is on the disk at `path`, which is `want`.
fn assert_saved(r: &Resp, path: &Path, want: &[u8]) {
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(fs::read(path).unwrap(), want);
    assert_eq!(
        r.json(),
        json!({"hash": hash(want), "size": want.len(), "mtime": mtime_of(path)})
    );
}

#[test]
fn a_browser_edits_another_cores_file() {
    let (a, cookie) = core();
    let b = TestCore::start(&[]);
    connect_to(&a, "m1", &b);
    let path = file(&b, "a.txt", b"text");
    let url = format!("/api/machines/m1{}", edit_url(&path, ""));
    let r = a.req("GET", &url, &[("Cookie", &cookie)], None);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["text"], "text");
    let body = edits(&path, b"text", "text", &[(4, 4, " more")]).to_string();
    let r = put(&a, &cookie, REMOTE_EDIT, body.as_bytes());
    assert_saved(&r, &path, b"text more");
    assert!(!a.home().join("work").exists());
}
