//! Html previews (PRD-37 I6, I7): the token a browser asks for, and `/files-view/<token>/…`,
//! which an iframe reads without a cookie. The remote machine is a fake (`common::remote`) or
//! another core in this process.

#![cfg(feature = "test-hooks")]

mod common;

use std::path::Path;

use common::machines::{connect_route, route_to};
use common::remote::ok_remote;
use common::{JSON, Resp, TestCore, sign_in};
use hub_core::machines::Route;
use serde_json::json;

/// A core with a password, and the cookie of a browser signed in to it.
fn core() -> (TestCore, String) {
    let c = TestCore::start(&[]);
    c.set_password(common::live::PASSWORD);
    let cookie = sign_in(&c);
    (c, cookie)
}

fn post(c: &TestCore, auth: &[(&str, &str)], path: &str, body: &str) -> Resp {
    let mut headers = auth.to_vec();
    headers.push(JSON);
    c.req("POST", path, &headers, Some(body))
}

fn issue(c: &TestCore, cookie: &str, machine: &str, path: &str) -> Resp {
    let body = json!({ "machine": machine, "path": path }).to_string();
    post(c, &[("Cookie", cookie)], "/api/files/view-token", &body)
}

fn renew(c: &TestCore, cookie: &str, token: &str) -> Resp {
    let body = json!({ "token": token }).to_string();
    post(
        c,
        &[("Cookie", cookie)],
        "/api/files/view-token/renew",
        &body,
    )
}

/// The token and address of a preview of `path` on this machine.
fn preview(c: &TestCore, cookie: &str, path: &Path) -> (String, String) {
    let r = issue(c, cookie, "local", &path.to_string_lossy());
    assert_eq!(r.status, 200, "{}", r.body);
    let v = r.json();
    (
        v["token"].as_str().unwrap().to_string(),
        v["url"].as_str().unwrap().to_string(),
    )
}

/// `path` as the core spells it.
fn normalized(c: &TestCore, path: &Path) -> String {
    hub_platform::normalize_dir(&path.to_string_lossy(), &c.home())
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

fn windows() -> bool {
    matches!(hub_platform::host_os(), hub_platform::HostOs::Windows)
}

/// The address I7 takes for this machine's `path`, spelled out as the design does: forward
/// slashes, one leading slash dropped, every byte of a segment but `A-Z a-z 0-9 - . _ ~ :`
/// percent-encoded.
fn address(token: &str, path: &str) -> String {
    let slashed = if windows() {
        path.replace('\\', "/")
    } else {
        path.to_string()
    };
    let rest = slashed.strip_prefix('/').unwrap_or(&slashed);
    let encoded: Vec<String> = rest
        .split('/')
        .map(|segment| {
            segment
                .bytes()
                .map(|b| {
                    if b.is_ascii_alphanumeric() || b"-._~:".contains(&b) {
                        (b as char).to_string()
                    } else {
                        format!("%{b:02X}")
                    }
                })
                .collect()
        })
        .collect();
    format!("/files-view/{token}/{}", encoded.join("/"))
}

#[test]
fn a_browser_gets_a_token_and_the_address_of_the_file() {
    let (c, cookie) = core();
    let file = c.home().join("report").join("index.html");
    let r = issue(&c, &cookie, "local", &file.to_string_lossy());
    assert_eq!(r.status, 200, "{}", r.body);
    let v = r.json();
    let token = v["token"].as_str().unwrap();
    assert_eq!(token.len(), 32, "{token}");
    assert!(token.bytes().all(|b| b.is_ascii_alphanumeric()), "{token}");
    assert_eq!(v["expiresIn"], 120);
    assert_eq!(v["url"], address(token, &normalized(&c, &file)));
    assert_eq!(r.header("cache-control"), Some("no-store"));
}

#[test]
fn a_token_is_for_a_browser_only() {
    let (c, _) = core();
    let body = json!({ "machine": "local", "path": c.home().join("a.html").to_string_lossy() })
        .to_string();
    let bearer = c.bearer();
    for auth in [
        vec![("Authorization", bearer.as_str())],
        vec![
            ("Authorization", bearer.as_str()),
            ("X-Alweice-Via", "browser"),
        ],
    ] {
        for path in ["/api/files/view-token", "/api/files/view-token/renew"] {
            let body = if path.ends_with("renew") {
                json!({ "token": "0".repeat(32) }).to_string()
            } else {
                body.clone()
            };
            let r = post(&c, &auth, path, &body);
            assert_eq!(r.status, 403, "{path} {auth:?}: {}", r.body);
            assert_eq!(r.code(), "BROWSER_ONLY", "{path} {auth:?}");
        }
    }
    assert_eq!(post(&c, &[], "/api/files/view-token", &body).status, 401);
}

#[test]
fn a_locked_device_gets_no_token() {
    let (c, cookie) = core();
    assert_eq!(
        post(&c, &[("Cookie", &cookie)], "/api/lock", "{}").status,
        204
    );
    let r = issue(
        &c,
        &cookie,
        "local",
        &c.home().join("a.html").to_string_lossy(),
    );
    assert_eq!(r.status, 423, "{}", r.body);
}

#[test]
fn a_request_that_does_not_name_a_file_is_refused() {
    let (c, cookie) = core();
    for body in [
        "[]",
        "\"x\"",
        "not json",
        r#"{"path":"/x"}"#,
        r#"{"machine":"local"}"#,
        r#"{"machine":1,"path":"/x"}"#,
        r#"{"machine":"local","path":["/x"]}"#,
    ] {
        let r = post(&c, &[("Cookie", &cookie)], "/api/files/view-token", body);
        assert_eq!(r.status, 400, "{body}: {}", r.body);
        assert_eq!(r.code(), "BAD_REQUEST", "{body}");
    }
    for path in ["report/index.html", ""] {
        let r = issue(&c, &cookie, "local", path);
        assert_eq!(r.status, 400, "{path}: {}", r.body);
        assert_eq!(r.code(), "DIR_NOT_ABSOLUTE", "{path}");
    }
    let r = renew(&c, &cookie, "");
    assert_eq!(r.status, 404, "{}", r.body);
    for body in ["{}", r#"{"token":1}"#, "[]"] {
        let r = post(
            &c,
            &[("Cookie", &cookie)],
            "/api/files/view-token/renew",
            body,
        );
        assert_eq!(r.status, 400, "{body}: {}", r.body);
        assert_eq!(r.code(), "BAD_REQUEST", "{body}");
    }
}

#[test]
fn a_machine_that_cannot_be_read_gets_no_token() {
    let (a, cookie) = core();
    connect_route(&a, "off", Route::Offline);
    connect_route(&a, "old", Route::Incompatible);
    for (machine, status, code) in [
        ("nope", 404, "MACHINE_NOT_FOUND"),
        ("off", 503, "MACHINE_OFFLINE"),
        ("old", 409, "MACHINE_INCOMPATIBLE"),
    ] {
        let r = issue(&a, &cookie, machine, "/home/wc/x.html");
        assert_eq!(r.status, status, "{machine}: {}", r.body);
        assert_eq!(r.code(), code, "{machine}");
    }
}

#[test]
fn a_remote_path_goes_into_the_address_as_it_is() {
    let (a, cookie) = core();
    let remote = ok_remote(&a);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    let r = issue(&a, &cookie, "m1", "/home/wc/a b/../x.html");
    assert_eq!(r.status, 200, "{}", r.body);
    let v = r.json();
    let token = v["token"].as_str().unwrap();
    assert_eq!(
        v["url"],
        format!("/files-view/{token}/home/wc/a%20b/../x.html")
    );
    assert!(
        remote
            .seen()
            .iter()
            .all(|s| !s.path.starts_with("/api/files")),
        "{:?}",
        remote.seen()
    );
}

#[test]
fn the_token_routes_are_never_forwarded() {
    let (a, cookie) = core();
    let remote = ok_remote(&a);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    for (rest, body) in [
        ("files/view-token", r#"{"machine":"local","path":"/x"}"#),
        ("files/view-token/renew", r#"{"token":"x"}"#),
    ] {
        let path = format!("/api/machines/m1/api/{rest}");
        let r = post(&a, &[("Cookie", &cookie)], &path, body);
        assert_eq!(r.status, 404, "{rest}: {}", r.body);
        assert_eq!(r.code(), "NOT_FORWARDED", "{rest}");
    }
    assert!(
        remote
            .seen()
            .iter()
            .all(|s| !s.path.starts_with("/api/files")),
        "{:?}",
        remote.seen()
    );
}

#[test]
fn a_token_is_renewed_by_the_device_it_was_issued_to_while_it_lives() {
    let (c, cookie) = core();
    let (token, _) = preview(&c, &cookie, &c.home().join("a.html"));
    c.clock.advance(100);
    let r = renew(&c, &cookie, &token);
    assert_eq!(r.status, 204, "{}", r.body);
    assert_eq!(r.header("cache-control"), Some("no-store"));

    let other = sign_in(&c);
    let r = renew(&c, &other, &token);
    assert_eq!(r.status, 404, "{}", r.body);
    assert_eq!(r.code(), "VIEW_TOKEN_GONE");
    assert_eq!(r.json()["error"]["message"], "This preview has expired.");

    let r = renew(&c, &cookie, &"0".repeat(32));
    assert_eq!(r.code(), "VIEW_TOKEN_GONE");

    c.clock.advance(121);
    let r = renew(&c, &cookie, &token);
    assert_eq!(r.status, 404, "{}", r.body);
    assert_eq!(r.code(), "VIEW_TOKEN_GONE");
}

#[test]
fn names_that_need_it_are_percent_encoded_in_the_address() {
    let (c, cookie) = core();
    // `?` cannot be in a Windows file name.
    let name = if windows() {
        "a b#1%41 報告.html"
    } else {
        "a b#1?%41 報告.html"
    };
    let file = c.home().join("r e").join(name);
    let (token, url) = preview(&c, &cookie, &file);
    assert_eq!(url, address(&token, &normalized(&c, &file)));
    let tail = url.rsplit('/').next().unwrap();
    for raw in [" ", "#", "?", "報"] {
        assert!(!tail.contains(raw), "{raw} in {url}");
    }
    assert!(tail.contains("%25"), "{url}");
}
