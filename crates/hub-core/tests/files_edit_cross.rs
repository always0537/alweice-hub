#![cfg(feature = "test-hooks")]

mod common;

use std::sync::Arc;

use common::machines::{connect_route, route_to};
use common::remote::{Answer, fake_remote};
use common::{Resp, TestCore, sign_in};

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
