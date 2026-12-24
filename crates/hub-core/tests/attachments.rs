//! The pictures sent to agents (PRD-51 I1, I2) over real HTTP: `PUT /api/attachments` and
//! `GET /api/attachments/{id}`, here and on another machine through the forward.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use common::machines::connect_to;
use common::{JSON, Resp, TestCore, files_under, sign_in};

const URL: &str = "/api/attachments";
const REMOTE_URL: &str = "/api/machines/m1/api/attachments";

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nrest";
/// `sha256sum` of [`PNG`].
const PNG_ID: &str = "f02a830cf03a1cf756c0461481db682bc9254a5a399f847494d33850c3ff7156.png";

fn core() -> (TestCore, String) {
    let c = TestCore::start(&[]);
    c.set_password(common::live::PASSWORD);
    let cookie = format!("Cookie: {}", sign_in(&c));
    (c, cookie)
}

/// Sends `body` to `url` with the header lines `headers`.
fn put(c: &TestCore, url: &str, headers: &[&str], body: &[u8]) -> Resp {
    let port = c.port;
    let mut head = format!(
        "PUT {url} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\n\
         Connection: close\r\nContent-Length: {}\r\n",
        body.len(),
    );
    for line in headers {
        head.push_str(&format!("{line}\r\n"));
    }
    head.push_str("\r\n");
    common::raw(port, &[head.as_bytes(), body].concat())
}

const MARK: &str = "X-Alweice-Upload: 1";

fn upload(c: &TestCore, cookie: &str, url: &str, body: &[u8]) -> Resp {
    // A browser names a picture's type; the core goes by the content alone.
    put(c, url, &[cookie, MARK, "Content-Type: image/bmp"], body)
}

fn get(c: &TestCore, cookie: &str, url: &str) -> Resp {
    let (_, value) = cookie.split_once(": ").unwrap();
    c.req("GET", url, &[("Cookie", value)], None)
}

fn id_of(r: &Resp) -> String {
    assert_eq!(r.status, 200, "{}", r.body);
    let body = r.json();
    assert_eq!(body.as_object().unwrap().len(), 1, "{body}");
    body["id"].as_str().unwrap().to_string()
}

fn assert_error(r: &Resp, status: u16, code: &str) {
    assert_eq!((r.status, r.code().as_str()), (status, code), "{}", r.body);
}

fn kept(c: &TestCore) -> Vec<PathBuf> {
    files_under(&c.data_dir().join("attachments"))
}

#[test]
fn each_format_is_kept_and_read_back() {
    let (c, cookie) = core();
    for (content, ending, media_type) in [
        (PNG, "png", "image/png"),
        (b"\xff\xd8\xff\xe0rest", "jpg", "image/jpeg"),
        (b"GIF87arest", "gif", "image/gif"),
        (b"GIF89arest", "gif", "image/gif"),
        (b"RIFF\x04\x00\x00\x00WEBPrest", "webp", "image/webp"),
    ] {
        let id = id_of(&upload(&c, &cookie, URL, content));
        let (hash, end) = id.split_once('.').unwrap();
        assert_eq!((hash.len(), end), (64, ending));
        assert_eq!(
            fs::read(c.data_dir().join("attachments").join(&id)).unwrap(),
            content
        );
        let r = get(&c, &cookie, &format!("{URL}/{id}"));
        assert_eq!(r.status, 200);
        assert_eq!(r.bytes, content);
        for (name, value) in [
            ("content-type", media_type),
            ("x-content-type-options", "nosniff"),
            ("content-security-policy", "sandbox; default-src 'none'"),
            ("cache-control", "private, max-age=86400"),
        ] {
            assert_eq!(r.all(name), [value], "{name}");
        }
    }
    assert_eq!(kept(&c).len(), 5);
}

#[test]
fn the_same_picture_is_kept_once_and_starts_its_30_days_again() {
    let (c, cookie) = core();
    assert_eq!(id_of(&upload(&c, &cookie, URL, PNG)), PNG_ID);
    let path = c.data_dir().join("attachments").join(PNG_ID);
    let long_ago = SystemTime::now() - Duration::from_secs(20 * 86_400);
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(long_ago)
        .unwrap();
    assert_eq!(id_of(&upload(&c, &cookie, URL, PNG)), PNG_ID);
    assert_eq!(kept(&c), std::slice::from_ref(&path));
    assert_eq!(fs::read(&path).unwrap(), PNG);
    let age = fs::metadata(&path)
        .unwrap()
        .modified()
        .unwrap()
        .elapsed()
        .unwrap_or_default();
    assert!(age < Duration::from_secs(60), "{age:?}");
}

#[test]
fn what_is_refused_is_not_kept() {
    let (c, cookie) = core();
    let mut big = PNG.to_vec();
    big.resize(3_750_001, 0);
    assert_error(&upload(&c, &cookie, URL, &big), 413, "PAYLOAD_TOO_LARGE");
    for content in [
        &b""[..],
        b"<svg xmlns='http://www.w3.org/2000/svg'/>",
        b"RIFF1234WAVE",
    ] {
        let r = upload(&c, &cookie, URL, content);
        assert_error(&r, 400, "NOT_A_PICTURE");
        assert_eq!(
            r.json()["error"]["message"],
            "This is not a PNG, JPEG, GIF or WebP picture."
        );
    }
    let no_mark = put(&c, URL, &[&cookie, "Content-Type: image/png"], PNG);
    assert_error(&no_mark, 415, "UNSUPPORTED_MEDIA_TYPE");
    let json = put(&c, URL, &[&cookie, "Content-Type: application/json"], PNG);
    assert_error(&json, 400, "BAD_REQUEST");
    assert_error(&put(&c, URL, &[MARK], PNG), 401, "UNAUTHORIZED");
    assert!(kept(&c).is_empty());

    big.truncate(3_750_000);
    id_of(&upload(&c, &cookie, URL, &big));
}

#[test]
fn only_a_kept_picture_is_read() {
    let (c, cookie) = core();
    let id = id_of(&upload(&c, &cookie, URL, PNG));
    let dir = c.data_dir().join("attachments");
    fs::write(dir.join("notes.png"), PNG).unwrap();
    fs::write(c.data_dir().join(&id), PNG).unwrap();
    let missing = format!("{}.png", "0".repeat(64));
    for name in [
        missing.as_str(),
        "notes.png",
        "..",
        "%2e%2e%2fhub.db",
        "..%2Fcore.json",
        "..%5Ccore.json",
        &format!("..%2F{id}"),
        &id.to_uppercase(),
        &id.replace(".png", ".jpg"),
        &id.replace(".png", ""),
        &format!("{id}%00"),
        "%ff",
    ] {
        let r = get(&c, &cookie, &format!("{URL}/{name}"));
        assert_error(&r, 404, "NOT_FOUND");
    }
    assert_eq!(c.get(&format!("{URL}/{id}")).status, 401);
    let (_, value) = cookie.split_once(": ").unwrap();
    let r = c.req("POST", "/api/lock", &[("Cookie", value), JSON], None);
    assert_eq!(r.status, 204, "{}", r.body);
    assert_eq!(get(&c, &cookie, &format!("{URL}/{id}")).status, 423);
    assert_eq!(upload(&c, &cookie, URL, PNG).status, 423);
}

#[test]
fn a_remote_machine_keeps_its_own_pictures() {
    let (a, cookie) = core();
    let (b, _) = core();
    connect_to(&a, "m1", &b);
    let mut big = PNG.to_vec();
    big.resize(3_750_000, 7);
    let id = id_of(&upload(&a, &cookie, REMOTE_URL, &big));
    assert!(kept(&a).is_empty());
    assert_eq!(kept(&b), [b.data_dir().join("attachments").join(&id)]);
    let r = get(&a, &cookie, &format!("{REMOTE_URL}/{id}"));
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(r.bytes == big);
    assert_eq!(r.header("content-type"), Some("image/png"));
    assert_eq!(
        r.header("content-security-policy"),
        Some("sandbox; default-src 'none'")
    );
    assert_error(
        &upload(&a, &cookie, REMOTE_URL, b"text"),
        400,
        "NOT_A_PICTURE",
    );
}
