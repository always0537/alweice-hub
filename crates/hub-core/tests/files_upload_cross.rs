#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::Path;

use common::machines::connect_to;
use common::{JSON, Resp, TestCore, sign_in};
use serde_json::json;

fn core() -> (TestCore, String) {
    let c = TestCore::start(&[]);
    c.set_password(common::live::PASSWORD);
    let cookie = sign_in(&c);
    (c, cookie)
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

fn binary() -> Vec<u8> {
    (0..(1 << 20) + 1).map(|i| (i % 256) as u8).collect()
}

fn remote_url(path: &str, query: &str) -> String {
    format!(
        "/api/machines/m1/api/files/upload?path={}&{query}",
        encode(path)
    )
}

#[test]
fn an_upload_reaches_another_cores_disk() {
    let (a, cookie) = core();
    let b = TestCore::start(&[]);
    connect_to(&a, "m1", &b);
    let path = b.home().join("up").join("f.bin");
    let body = binary();
    let r = put(
        &a,
        &cookie,
        &remote_url(&path.to_string_lossy(), "conflict=fail"),
        &body,
    );
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json(), json!({"path": normalized(&b, &path)}));
    assert!(fs::read(&path).unwrap() == body);

    let plan_body = json!({
        "dest": b.home().to_string_lossy(),
        "items": [{"rel": "up/f.bin", "kind": "file", "size": 1}],
    })
    .to_string();
    let r = a.req(
        "POST",
        "/api/machines/m1/api/files/upload/plan",
        &[("Cookie", &cookie), JSON],
        Some(&plan_body),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(
        r.json()["conflicts"],
        json!([{"rel": "up/f.bin", "existing": "file", "incoming": "file"}])
    );
}
