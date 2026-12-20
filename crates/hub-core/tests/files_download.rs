//! `GET /api/files/download` (PRD-37 I5) over real HTTP: a file as it is on disk, who may
//! download, and what an error before the first byte says.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::{Resp, TestCore, sign_in};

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

fn url(path: &Path) -> String {
    format!(
        "/api/files/download?path={}",
        encode(&path.to_string_lossy())
    )
}

fn download(c: &TestCore, cookie: &str, path: &Path) -> Resp {
    c.req("GET", &url(path), &[("Cookie", cookie)], None)
}

fn assert_no_store(r: &Resp, what: &str) {
    assert_eq!(r.all("cache-control"), ["no-store"], "{what}");
}

/// `home/<name>` holding `bytes`.
fn file(c: &TestCore, name: &str, bytes: &[u8]) -> PathBuf {
    let path = c.home().join(name);
    fs::write(&path, bytes).unwrap();
    path
}

/// More than 1 MiB of every byte value, NUL and bytes that are never UTF-8 included.
fn binary() -> Vec<u8> {
    (0..1024 * 1024 + 4097u32)
        .map(|i| (i.wrapping_mul(31) % 256) as u8)
        .collect()
}

#[test]
fn a_file_comes_as_it_is_on_disk() {
    let (c, cookie) = core();
    let bytes = binary();
    assert!(bytes.contains(&0) && std::str::from_utf8(&bytes).is_err());
    let path = file(&c, "data.bin", &bytes);
    let r = download(&c, &cookie, &path);
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(r.bytes == bytes, "the body differs from the file");
    assert_eq!(
        r.header("content-length"),
        Some(bytes.len().to_string().as_str())
    );
    assert_eq!(r.header("content-type"), Some("application/octet-stream"));
    assert_eq!(
        r.header("content-disposition"),
        Some("attachment; filename*=UTF-8''data.bin")
    );
    assert_no_store(&r, "file");
}

#[test]
fn a_file_keeps_its_name() {
    let (c, cookie) = core();
    let path = file(&c, "報告 v2#1.md", b"# hi\n");
    let r = download(&c, &cookie, &path);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(
        r.header("content-disposition"),
        Some("attachment; filename*=UTF-8''%E5%A0%B1%E5%91%8A%20v2%231.md")
    );
    assert_eq!(r.bytes, b"# hi\n");
}

#[test]
fn an_empty_file_is_downloaded_empty() {
    let (c, cookie) = core();
    let path = file(&c, "empty.txt", b"");
    let r = download(&c, &cookie, &path);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.header("content-length"), Some("0"));
    assert!(r.bytes.is_empty());
}

#[test]
fn what_cannot_be_downloaded_is_said_before_any_byte() {
    let (c, cookie) = core();
    let missing = c.home().join("nope.txt");
    let r = download(&c, &cookie, &missing);
    assert_eq!(
        (r.status, r.code().as_str()),
        (404, "FILE_NOT_FOUND"),
        "{}",
        r.body
    );
    assert_no_store(&r, "missing");
    for raw in ["", "relative/a.txt"] {
        let path = format!("/api/files/download?path={}", encode(raw));
        let r = c.req("GET", &path, &[("Cookie", &cookie)], None);
        assert_eq!(
            (r.status, r.code().as_str()),
            (400, "DIR_NOT_ABSOLUTE"),
            "{raw:?}: {}",
            r.body
        );
        assert_no_store(&r, raw);
    }
}

#[cfg(unix)]
#[test]
fn a_fifo_is_not_a_file_and_is_never_opened() {
    let (c, cookie) = core();
    let fifo = c.home().join("pipe");
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap();
    assert!(made.success());
    let started = std::time::Instant::now();
    let r = download(&c, &cookie, &fifo);
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    assert_eq!(
        (r.status, r.code().as_str()),
        (400, "NOT_A_FILE"),
        "{}",
        r.body
    );
    assert_no_store(&r, "fifo");
}

#[cfg(unix)]
#[test]
fn a_file_without_read_permission_is_unreadable() {
    use std::os::unix::fs::PermissionsExt;

    let (c, cookie) = core();
    let path = file(&c, "secret.txt", b"secret");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read(&path).is_ok() {
        // root reads it anyway; CI does not run as root.
        return;
    }
    let r = download(&c, &cookie, &path);
    assert_eq!(
        (r.status, r.code().as_str()),
        (400, "FILE_UNREADABLE"),
        "{}",
        r.body
    );
    assert_no_store(&r, "unreadable");
}

#[test]
fn only_a_browser_downloads() {
    let (c, cookie) = core();
    let path = file(&c, "a.txt", b"abc");
    let bearer = c.bearer();
    let r = c.req("GET", &url(&path), &[("Authorization", &bearer)], None);
    assert_eq!(
        (r.status, r.code().as_str()),
        (403, "BROWSER_ONLY"),
        "{}",
        r.body
    );
    let r = c.req("GET", &url(&path), &[("Authorization", &bearer), VIA], None);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.bytes, b"abc");
    let r = c.req("GET", &url(&path), &[], None);
    assert_eq!(r.status, 401, "{}", r.body);
    let r = download(&c, &cookie, &path);
    assert_eq!(r.status, 200, "{}", r.body);
}
