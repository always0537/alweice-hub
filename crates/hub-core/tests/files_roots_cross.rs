//! `/api/files/roots` (PRD-43) of another machine, through the forward. The other tests of the
//! route are in hub-files.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::machines::{connect_route, connect_to, route_to};
use common::remote::ok_remote;
use common::{JSON, Resp, TestCore, sign_in};
use serde_json::json;

const ROOTS: &str = "/api/files/roots";
const VIA: (&str, &str) = ("X-Alweice-Via", "browser");

/// A core with a password, and the cookie of a browser signed in to it.
fn core() -> (TestCore, String) {
    let c = TestCore::start(&[]);
    c.set_password(common::live::PASSWORD);
    let cookie = sign_in(&c);
    (c, cookie)
}

/// Makes the folder `rel` in the home folder.
fn folder(c: &TestCore, rel: &str) -> PathBuf {
    let path = rel.split('/').fold(c.home(), |p, part| p.join(part));
    fs::create_dir_all(&path).unwrap();
    path
}

/// `path` as the core spells it.
fn text(c: &TestCore, path: &Path) -> String {
    hub_platform::normalize_dir(&path.to_string_lossy(), &c.home())
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

fn post(c: &TestCore, cookie: &str, path: &str, body: &str) -> Resp {
    c.req("POST", path, &[("Cookie", cookie), JSON], Some(body))
}

fn paths_in(r: &Resp) -> Vec<String> {
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["folders"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap().to_string())
        .collect()
}

/// What the core keeps, for one no browser can ask.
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
fn another_machines_list() {
    let (a, cookie) = core();
    let b = TestCore::start(&[]);
    connect_to(&a, "m1", &b);
    let there = folder(&b, "there");
    let forwarded = format!("/api/machines/m1{ROOTS}");
    let body = json!({ "path": there.to_string_lossy() }).to_string();
    let r = post(&a, &cookie, &forwarded, &body);
    assert_eq!(r.status, 204, "{}", r.body);
    let r = a.req("GET", &forwarded, &[("Cookie", &cookie)], None);
    assert_eq!(paths_in(&r), [text(&b, &there)]);
    assert_eq!((kept(&a), kept(&b)), (0, 1));

    let remote = ok_remote(&a);
    connect_route(&a, "m2", route_to(remote.port, &remote.token));
    let forwarded = format!("/api/machines/m2{ROOTS}");
    let bearer = a.bearer();
    for auth in [
        vec![("Authorization", bearer.as_str()), JSON],
        vec![("Authorization", bearer.as_str()), VIA, JSON],
    ] {
        assert_error(&a.req("GET", &forwarded, &auth, None), 403, "BROWSER_ONLY");
        assert_error(
            &a.req("POST", &forwarded, &auth, Some(&body)),
            403,
            "BROWSER_ONLY",
        );
    }
    assert!(remote.seen_at(ROOTS).is_empty());
}
