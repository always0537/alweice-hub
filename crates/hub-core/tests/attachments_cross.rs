//! The pictures sent to agents (PRD-51 I1, I2) on another machine, through the forward. The other
//! tests of `/api/attachments` are in hub-sessions.

#![cfg(feature = "test-hooks")]

mod common;

use std::path::PathBuf;

use common::machines::connect_to;
use common::{Resp, TestCore, files_under, sign_in};

const REMOTE_URL: &str = "/api/machines/m1/api/attachments";

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nrest";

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
