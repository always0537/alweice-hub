#![cfg(feature = "testing")]

mod common;

use std::fs;
use std::path::Path;

use common::{JSON, Resp, TestCore, sign_in};
use serde_json::json;

fn core() -> (TestCore, String) {
    let c = common::start();
    c.set_password(common::live::PASSWORD);
    let cookie = sign_in(&c);
    (c, cookie)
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

fn upload_url(path: &Path, query: &str) -> String {
    format!(
        "/api/files/upload?path={}&{query}",
        encode(&path.to_string_lossy())
    )
}

fn upload_request(c: &TestCore, url: &str, headers: &[&str], body: &[u8]) -> Vec<u8> {
    let mut head = format!(
        "PUT {url} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\n\
         X-Alweice-Upload: 1\r\nConnection: close\r\n",
        port = c.port
    );
    for line in headers {
        head.push_str(line);
        head.push_str("\r\n");
    }
    head.push_str("\r\n");
    let mut request = head.into_bytes();
    request.extend_from_slice(body);
    request
}

const OCTETS: &str = "Content-Type: application/octet-stream";

fn put_as(c: &TestCore, auth: &str, url: &str, body: &[u8]) -> Resp {
    let len = format!("Content-Length: {}", body.len());
    common::raw(c.port, &upload_request(c, url, &[auth, OCTETS, &len], body))
}

fn put(c: &TestCore, cookie: &str, url: &str, body: &[u8]) -> Resp {
    put_as(c, &format!("Cookie: {cookie}"), url, body)
}

fn normalized(c: &TestCore, path: &Path) -> String {
    hub_platform::normalize_dir(&path.to_string_lossy(), &c.home())
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

fn part_files(dir: &Path) -> Vec<String> {
    fs::read_dir(dir)
        .map(|entries| {
            entries
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .filter(|n| n.contains(".alweice-part-"))
                .collect()
        })
        .unwrap_or_default()
}

fn binary() -> Vec<u8> {
    (0..(1 << 20) + 1).map(|i| (i % 256) as u8).collect()
}

#[test]
fn an_upload_is_written_byte_for_byte() {
    let (c, cookie) = core();
    let up = c.home().join("up");
    fs::create_dir_all(&up).unwrap();
    let path = up.join("data.bin");
    let body = binary();
    let r = put(&c, &cookie, &upload_url(&path, "conflict=fail"), &body);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json(), json!({"path": normalized(&c, &path)}));
    assert_eq!(r.header("cache-control"), Some("no-store"));
    assert!(fs::read(&path).unwrap() == body);
    assert_eq!(part_files(&up), Vec::<String>::new());
}

#[test]
fn upload_request_errors() {
    let (c, cookie) = core();
    let home = c.home();
    let ok = upload_url(&home.join("x.txt"), "conflict=fail");
    let auth = format!("Cookie: {cookie}");

    let chunked = upload_request(
        &c,
        &ok,
        &[&auth, OCTETS, "Transfer-Encoding: chunked"],
        b"3\r\nabc\r\n0\r\n\r\n",
    );
    assert_error(&common::raw(c.port, &chunked), 400, "BAD_REQUEST");
    let text = upload_request(
        &c,
        &ok,
        &[&auth, "Content-Type: text/plain", "Content-Length: 3"],
        b"abc",
    );
    assert_error(&common::raw(c.port, &text), 400, "BAD_REQUEST");
    for query in ["", "conflict=", "conflict=maybe", "conflict=fail&dir=2"] {
        let r = put(&c, &cookie, &upload_url(&home.join("x.txt"), query), b"abc");
        assert_error(&r, 400, "BAD_REQUEST");
    }
    let r = put(
        &c,
        &cookie,
        &upload_url(&home.join("d"), "conflict=fail&dir=1"),
        b"abc",
    );
    assert_error(&r, 400, "BAD_REQUEST");
    let r = put(&c, &cookie, "/api/files/upload?conflict=fail", b"abc");
    assert_error(&r, 400, "BAD_REQUEST");
    let r = put(
        &c,
        &cookie,
        &upload_url(Path::new("up/x.txt"), "conflict=fail"),
        b"abc",
    );
    assert_error(&r, 400, "DIR_NOT_ABSOLUTE");
    for locked in [
        c.data_dir().join("x.txt"),
        c.data_dir().join("new").join("sub").join("x.txt"),
    ] {
        let r = put(&c, &cookie, &upload_url(&locked, "conflict=fail"), b"abc");
        assert_error(&r, 403, "PATH_LOCKED");
        assert!(!locked.exists());
    }
    assert!(!c.data_dir().join("new").exists());
    assert!(!home.join("x.txt").exists());
    assert!(!home.join("d").exists());
}

#[test]
fn uploads_take_a_signed_in_browser() {
    let (c, cookie) = core();
    let home = c.home();
    let path = home.join("x.txt");
    let url = upload_url(&path, "conflict=fail");
    let plan_body = json!({"dest": home.to_string_lossy(), "items": []}).to_string();

    let bearer = format!("Authorization: {}", c.bearer());
    assert_error(&put_as(&c, &bearer, &url, b"abc"), 403, "BROWSER_ONLY");
    let r = c.req(
        "POST",
        "/api/files/upload/plan",
        &[("Authorization", &c.bearer()), JSON],
        Some(&plan_body),
    );
    assert_error(&r, 403, "BROWSER_ONLY");

    assert_eq!(put_as(&c, "X-Nothing: 1", &url, b"abc").status, 401);
    let r = c.req("POST", "/api/files/upload/plan", &[JSON], Some(&plan_body));
    assert_eq!(r.status, 401, "{}", r.body);

    let r = c.req("POST", "/api/lock", &[("Cookie", &cookie), JSON], None);
    assert_eq!(r.status, 204, "{}", r.body);
    assert_error(&put(&c, &cookie, &url, b"abc"), 423, "LOCKED");
    let r = c.req(
        "POST",
        "/api/files/upload/plan",
        &[("Cookie", &cookie), JSON],
        Some(&plan_body),
    );
    assert_error(&r, 423, "LOCKED");
    assert!(!path.exists());
}
