//! Uploading files (PRD-38) to another machine, through the forward. The other tests of
//! `/api/files/upload` are in hub-files.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::Path;

use std::sync::Arc;

use common::machines::{connect_route, connect_to, route_to};
use common::remote::{Answer, FakeRemote, fake_remote, ok_remote};
use common::{JSON, Resp, TestCore, sign_in};
use hub_core::machines::{MachineState, Reason};
use serde_json::json;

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

/// A streamed upload's request: its `Host`, `Origin`, `X-Alweice-Upload: 1` and
/// `Connection: close`, then `headers` (whole lines), then `body`.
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

/// Uploads `body` whole, signed in with the `auth` header line.
fn put_as(c: &TestCore, auth: &str, url: &str, body: &[u8]) -> Resp {
    let len = format!("Content-Length: {}", body.len());
    common::raw(c.port, &upload_request(c, url, &[auth, OCTETS, &len], body))
}

/// Uploads `body` whole as the web app does.
fn put(c: &TestCore, cookie: &str, url: &str, body: &[u8]) -> Resp {
    put_as(c, &format!("Cookie: {cookie}"), url, body)
}

/// `path` as the core spells it.
fn normalized(c: &TestCore, path: &Path) -> String {
    hub_platform::normalize_dir(&path.to_string_lossy(), &c.home())
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

/// 1 MiB and one byte, with NULs and bytes that are not UTF-8.
fn binary() -> Vec<u8> {
    (0..(1 << 20) + 1).map(|i| (i % 256) as u8).collect()
}

/// An upload of `path` on machine `m1`, through this core.
fn remote_url(path: &str, query: &str) -> String {
    format!(
        "/api/machines/m1/api/files/upload?path={}&{query}",
        encode(path)
    )
}

#[test]
fn an_upload_is_streamed_to_a_remote_with_its_length() {
    let (a, cookie) = core();
    let remote = ok_remote(&a);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    let body: Vec<u8> = (0..200 * 1024).map(|i| b'a' + (i % 26) as u8).collect();
    let r = put(&a, &cookie, &remote_url("/x", "conflict=fail"), &body);
    assert_eq!(r.status, 200, "{}", r.body);
    let seen = remote.seen_at("/api/files/upload");
    assert_eq!(seen.len(), 1, "{seen:?}");
    let seen = &seen[0];
    assert_eq!(seen.method, "PUT");
    assert_eq!(seen.header("content-length"), Some("204800"));
    assert_eq!(seen.header("transfer-encoding"), None);
    assert_eq!(seen.body.len(), 204_800);
    assert!(seen.body.as_bytes() == body.as_slice());
    assert_eq!(seen.header("x-alweice-via"), Some("browser"));
    assert_eq!(seen.header("x-alweice-upload"), Some("1"));
    assert_eq!(
        seen.header("authorization"),
        Some(format!("Bearer {}", remote.token).as_str())
    );
    assert_eq!(seen.header("origin"), None);
    assert_eq!(seen.header("cookie"), None);
    assert_eq!(seen.query.as_deref(), Some("path=%2Fx&conflict=fail"));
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

/// A remote whose sign-in turns every upload away.
fn refusing_remote(c: &TestCore) -> FakeRemote {
    fake_remote(
        c,
        Arc::new(|seen, _| {
            if seen.path == "/api/files/upload" {
                Answer::json(
                    401,
                    r#"{"error":{"code":"UNAUTHORIZED","message":"Sign in first."}}"#,
                )
            } else {
                Answer::json(200, "{}")
            }
        }),
    )
}

#[test]
fn a_refused_upload_is_not_sent_again() {
    let (a, cookie) = core();
    let remote = refusing_remote(&a);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    a.machines()
        .set_token_for_test(&"m1".to_string(), "new-token");
    let r = put(&a, &cookie, &remote_url("/x", "conflict=fail"), b"abc");
    assert_error(&r, 424, "MACHINE_UNREACHABLE");
    assert_eq!(remote.seen_at("/api/files/upload").len(), 1);
    assert_eq!(
        a.machines().get(&"m1".to_string()).unwrap().state,
        MachineState::Connected
    );
}

#[test]
fn a_refused_upload_without_a_new_token_takes_the_machine_offline() {
    let (a, cookie) = core();
    let remote = refusing_remote(&a);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    let r = put(&a, &cookie, &remote_url("/x", "conflict=fail"), b"abc");
    assert_error(&r, 503, "MACHINE_OFFLINE");
    assert_eq!(remote.seen_at("/api/files/upload").len(), 1);
    let view = a.machines().get(&"m1".to_string()).unwrap();
    assert_eq!(
        (view.state, view.reason),
        (MachineState::Offline, Some(Reason::HubMissing))
    );
}

#[test]
fn this_cores_token_never_uploads_to_a_remote() {
    let (a, _) = core();
    let remote = ok_remote(&a);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    let url = remote_url("/x", "conflict=fail");
    let bearer = format!("Authorization: {}", a.bearer());
    for auth in [
        bearer.clone(),
        format!("{bearer}\r\nX-Alweice-Via: browser"),
    ] {
        assert_error(&put_as(&a, &auth, &url, b"abc"), 403, "BROWSER_ONLY");
    }
    assert!(remote.seen_at("/api/files/upload").is_empty());
}
