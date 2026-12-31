#![cfg(feature = "testing")]

mod common;

use std::fs;
use std::path::PathBuf;

use common::{JSON, Resp, TestCore, sign_in};
use serde_json::json;

const ROOTS: &str = "/api/files/roots";

fn core() -> (TestCore, String) {
    let c = common::start();
    c.set_password(common::live::PASSWORD);
    let cookie = sign_in(&c);
    (c, cookie)
}

fn folder(c: &TestCore, rel: &str) -> PathBuf {
    let path = rel.split('/').fold(c.home(), |p, part| p.join(part));
    fs::create_dir_all(&path).unwrap();
    path
}

fn kept(c: &TestCore) -> i64 {
    c.db()
        .query_row("SELECT COUNT(*) FROM file_roots", [], |r| r.get(0))
        .unwrap()
}

fn assert_error(r: &Resp, status: u16, code: &str) {
    assert_eq!(r.status, status, "{}", r.body);
    assert_eq!(r.code(), code, "{}", r.body);
}

#[test]
fn the_list_takes_a_browser() {
    let (c, cookie) = core();
    let body = json!({ "path": folder(&c, "a").to_string_lossy() }).to_string();
    let bearer = c.bearer();
    let both = |headers: &[(&str, &str)]| {
        [
            c.req("GET", ROOTS, headers, None),
            c.req("POST", ROOTS, &[headers, &[JSON]].concat(), Some(&body)),
        ]
    };
    for r in both(&[("Authorization", &bearer)]) {
        assert_error(&r, 403, "BROWSER_ONLY");
    }
    for r in both(&[]) {
        assert_eq!(r.status, 401, "{}", r.body);
    }
    let r = c.req("POST", "/api/lock", &[("Cookie", &cookie), JSON], None);
    assert_eq!(r.status, 204, "{}", r.body);
    for r in both(&[("Cookie", &cookie)]) {
        assert_error(&r, 423, "LOCKED");
    }
    assert_eq!(kept(&c), 0);
}
