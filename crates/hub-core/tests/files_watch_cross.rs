//! `POST /api/files/watch` (PRD-37 I16) of another machine, through the forward. The other tests of
//! the route are in hub-files.

#![cfg(feature = "test-hooks")]

mod common;

use common::machines::connect_to;
use common::{JSON, TestCore, sign_in};
use serde_json::json;

const WATCH: &str = "/api/files/watch";

/// A core with a password, and the cookie of a browser signed in to it.
fn core() -> (TestCore, String) {
    let c = TestCore::start(&[]);
    c.set_password(common::live::PASSWORD);
    let cookie = sign_in(&c);
    (c, cookie)
}

#[test]
fn a_remote_machines_lease_is_kept_by_the_remote() {
    let (a, cookie) = core();
    let b = TestCore::start(&[]);
    connect_to(&a, "m1", &b);
    let body = json!({ "paths": [b.home()] }).to_string();
    let path = format!("/api/machines/m1{WATCH}");
    let r = a.req("POST", &path, &[("Cookie", &cookie), JSON], Some(&body));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(b.watched_dirs(), 1);
    assert_eq!(a.watched_dirs(), 0);
    let bearer = a.bearer();
    let r = a.req(
        "POST",
        &path,
        &[("Authorization", &bearer), JSON],
        Some(&body),
    );
    assert_eq!(r.status, 403, "{}", r.body);
    assert_eq!(r.code(), "BROWSER_ONLY");
}
