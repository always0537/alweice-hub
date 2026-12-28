//! Copying in the background (PRD-38 I12) on another machine, through the forward. The other tests
//! of the jobs are in hub-files.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::Path;
use std::time::Duration;

use common::machines::{connect_route, connect_to, route_to};
use common::remote::ok_remote;
use common::{JSON, Resp, TestCore, sign_in};
use serde_json::{Value, json};

const VIA: (&str, &str) = ("X-Alweice-Via", "browser");
const JOBS: &str = "/api/files/jobs";

/// A core with a password, and the cookie of a browser signed in to it.
fn core() -> (TestCore, String) {
    let c = TestCore::start(&[]);
    c.set_password(common::live::PASSWORD);
    let cookie = sign_in(&c);
    (c, cookie)
}

fn post(c: &TestCore, cookie: &str, path: &str, body: &Value) -> Resp {
    c.req(
        "POST",
        path,
        &[("Cookie", cookie), JSON],
        Some(&body.to_string()),
    )
}

fn text(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn assert_error(r: &Resp, status: u16, code: &str) {
    assert_eq!(r.status, status, "{}", r.body);
    assert_eq!(r.code(), code, "{}", r.body);
}

/// `home/src/a.txt` and `home/dest/`.
fn one_file(c: &TestCore) -> (std::path::PathBuf, std::path::PathBuf) {
    let (src, dest) = (c.home().join("src"), c.home().join("dest"));
    fs::create_dir_all(&src).unwrap();
    fs::create_dir_all(&dest).unwrap();
    fs::write(src.join("a.txt"), b"a").unwrap();
    (src.join("a.txt"), dest)
}

/// The five routes, by method and path, for job `id`.
fn routes(id: &str) -> Vec<(&'static str, String, Option<String>)> {
    let body = Some(json!({"answers": {}}).to_string());
    vec![
        ("GET", JOBS.to_string(), None),
        (
            "POST",
            JOBS.to_string(),
            Some(json!({"op": "copy", "sources": ["~/src/a.txt"], "dest": "~/dest"}).to_string()),
        ),
        ("POST", format!("{JOBS}/{id}/answer"), body.clone()),
        ("POST", format!("{JOBS}/{id}/cancel"), body.clone()),
        ("POST", format!("{JOBS}/{id}/dismiss"), body),
    ]
}

#[test]
fn this_cores_token_never_reaches_a_remotes_jobs() {
    let (a, _) = core();
    let remote = ok_remote(&a);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    let bearer = a.bearer();
    for (method, path, body) in routes("01JF0000000000000000000000") {
        for auth in [
            vec![("Authorization", bearer.as_str()), JSON],
            vec![("Authorization", bearer.as_str()), VIA, JSON],
        ] {
            let r = a.req(
                method,
                &format!("/api/machines/m1{path}"),
                &auth,
                body.as_deref(),
            );
            assert_error(&r, 403, "BROWSER_ONLY");
        }
        assert!(remote.seen_at(&path).is_empty(), "{path}");
    }
}

#[test]
fn a_browser_pastes_on_another_core() {
    let (a, cookie) = core();
    let b = TestCore::start(&[]);
    let (file, dest) = one_file(&b);
    connect_to(&a, "m1", &b);
    let r = post(
        &a,
        &cookie,
        &format!("/api/machines/m1{JOBS}"),
        &json!({"op": "copy", "sources": [text(&file)], "dest": text(&dest)}),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    let id = r.json()["job"]["id"].as_str().unwrap().to_string();
    common::machines::eventually(Duration::from_secs(20), "done on b", || {
        let r = a.req(
            "GET",
            &format!("/api/machines/m1{JOBS}"),
            &[("Cookie", &cookie)],
            None,
        );
        assert_eq!(r.status, 200, "{}", r.body);
        r.json()["jobs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|j| j["id"] == id.as_str() && j["state"] == "done")
    });
    assert_eq!(fs::read(b.home().join("dest").join("a.txt")).unwrap(), b"a");
}
