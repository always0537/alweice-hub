//! Html previews (PRD-37 I6, I7): the token a browser asks for, and `/files-view/<token>/…`,
//! which an iframe reads without a cookie. The remote machine is a fake (`common::remote`) or
//! another core in this process.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use common::machines::{connect_route, route_to, test_row};
use common::remote::{Answer, fake_remote, ok_remote};
use common::{JSON, Resp, TestCore, sign_in};
use hub_core::machines::{Reason, Route};
use serde_json::json;

/// What the web app's own page says, to tell it from an answer of `/files-view`.
const HUB_PAGE: &str = "<!doctype html><title>the hub</title>";
const EXPIRED: &str = "This preview has expired. Close and reopen the file.";

/// A core with a password and a web app, and the cookie of a browser signed in to it.
fn core() -> (TestCore, String) {
    let c = TestCore::start(&[("index.html", HUB_PAGE)]);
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

fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

/// `GET url` as a sandboxed frame sends it: no cookie.
fn view(c: &TestCore, url: &str) -> Resp {
    c.get(url)
}

/// The policy every `/files-view` answer of `c` has.
fn policy(c: &TestCore) -> String {
    let host = format!("127.0.0.1:{}", c.port);
    format!(
        "sandbox allow-scripts allow-popups allow-popups-to-escape-sandbox; \
         default-src * data: blob: 'unsafe-inline' 'unsafe-eval'; \
         frame-ancestors http://{host} https://{host}"
    )
}

/// The headers every `/files-view` answer of `c` has, and none that would let a page read it
/// from another origin.
fn assert_view_headers(c: &TestCore, r: &Resp, what: &str) {
    assert_eq!(r.all("content-security-policy"), [policy(c)], "{what}");
    assert_eq!(r.all("cache-control"), ["no-store"], "{what}");
    assert_eq!(r.header("referrer-policy"), Some("no-referrer"), "{what}");
    assert_eq!(r.header("access-control-allow-origin"), None, "{what}");
}

/// A plain-text answer with `status` and `body`, not the API's JSON nor the web app's page.
fn assert_plain(c: &TestCore, r: &Resp, status: u16, body: &str, what: &str) {
    assert_eq!(r.status, status, "{what}: {}", r.body);
    assert_eq!(
        r.header("content-type"),
        Some("text/plain; charset=utf-8"),
        "{what}"
    );
    assert_eq!(r.body, body, "{what}");
    assert_view_headers(c, r, what);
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
    for (method, rest, body) in [
        (
            "POST",
            "files/view-token",
            r#"{"machine":"local","path":"/x"}"#,
        ),
        ("POST", "files/view-token/renew", r#"{"token":"x"}"#),
        ("PUT", "files/view-text?token=x", "{}"),
    ] {
        let path = format!("/api/machines/m1/api/{rest}");
        let r = a.req(method, &path, &[("Cookie", &cookie), JSON], Some(body));
        assert_eq!(r.status, 404, "{rest}: {}", r.body);
        assert_eq!(r.code(), "NOT_FORWARDED", "{rest}");
    }
    // As the web app sends a text: not an upload on another machine's address.
    let path = "/api/machines/m1/api/files/view-text?token=x";
    let r = put_text_to(&a, path, &[("Cookie", &cookie), MARK, OCTETS], b"x");
    assert_eq!(r.status, 415, "{}", r.body);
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

#[test]
fn a_frame_reads_the_file_without_a_cookie() {
    let (c, cookie) = core();
    let file = c.home().join("report").join("index.html");
    let page = b"<!doctype html><link rel=stylesheet href=style.css><p>\xe5\xa0\xb1\xe5\x91\x8a";
    write(&file, page);
    let (_, url) = preview(&c, &cookie, &file);
    let r = view(&c, &url);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.bytes, page);
    assert_eq!(r.header("content-type"), Some("text/html"));
    assert_eq!(
        r.header("content-length"),
        Some(page.len().to_string().as_str())
    );
    assert_view_headers(&c, &r, "the page");
}

#[test]
fn relative_links_reach_any_file_of_the_machine() {
    let (c, cookie) = core();
    let home = c.home();
    write(&home.join("report").join("index.html"), b"<p>");
    write(&home.join("report").join("style.css"), b"p{}");
    write(&home.join("assets").join("logo.png"), b"\x89PNG");
    write(&home.join("other").join("notes.txt"), b"notes");
    let (token, url) = preview(&c, &cookie, &home.join("report").join("index.html"));
    // As the browser resolves `style.css` and `../assets/logo.png` against the page's address.
    let dir = url.rsplit_once('/').unwrap().0;
    let up = dir.rsplit_once('/').unwrap().0;
    let other = address(
        &token,
        &normalized(&c, &home.join("other").join("notes.txt")),
    );
    for (url, kind, bytes) in [
        (format!("{dir}/style.css"), "text/css", &b"p{}"[..]),
        (format!("{up}/assets/logo.png"), "image/png", b"\x89PNG"),
        (other, "text/plain", b"notes"),
    ] {
        let r = view(&c, &url);
        assert_eq!(r.status, 200, "{url}: {}", r.body);
        assert_eq!(r.header("content-type"), Some(kind), "{url}");
        assert_eq!(r.bytes, bytes, "{url}");
    }
}

#[test]
fn a_file_whose_name_needs_encoding_is_read_by_its_address() {
    let (c, cookie) = core();
    let name = if windows() {
        "a b#1%41 報告.html"
    } else {
        "a b#1?%41 報告.html"
    };
    let file = c.home().join("r e").join(name);
    write(&file, b"named");
    let (_, url) = preview(&c, &cookie, &file);
    let r = view(&c, &url);
    assert_eq!(r.status, 200, "{url}: {}", r.body);
    assert_eq!(r.body, "named");
}

#[test]
fn a_renewed_token_outlives_its_first_120_seconds() {
    let (c, cookie) = core();
    let file = c.home().join("a.html");
    write(&file, b"a");
    let (token, url) = preview(&c, &cookie, &file);
    c.clock.advance(100);
    assert_eq!(renew(&c, &cookie, &token).status, 204);
    c.clock.advance(100);
    let r = view(&c, &url);
    assert_eq!(r.status, 200, "{}", r.body);
}

#[test]
fn a_token_that_is_gone_gets_the_expired_text() {
    let (c, cookie) = core();
    let file = c.home().join("a.html");
    write(&file, b"a");
    let (_, url) = preview(&c, &cookie, &file);
    let unknown = format!("/files-view/{}/x/a.html", "a1".repeat(16));
    assert_plain(&c, &view(&c, &unknown), 403, EXPIRED, "unknown");
    c.clock.advance(121);
    assert_plain(&c, &view(&c, &url), 403, EXPIRED, "expired");
}

#[test]
fn locking_or_signing_out_the_device_ends_its_previews() {
    for (route, what) in [("/api/lock", "locked"), ("/api/auth/logout", "signed out")] {
        let (c, cookie) = core();
        let file = c.home().join("a.html");
        write(&file, b"a");
        let (_, url) = preview(&c, &cookie, &file);
        assert_eq!(view(&c, &url).status, 200, "{what}");
        let r = post(&c, &[("Cookie", &cookie)], route, "{}");
        assert_eq!(r.status, 204, "{route}: {}", r.body);
        assert_plain(&c, &view(&c, &url), 403, EXPIRED, what);
    }
}

#[test]
fn addresses_without_a_token_and_a_path_are_not_found() {
    let (c, cookie) = core();
    let file = c.home().join("a.html");
    write(&file, b"a");
    let (token, _) = preview(&c, &cookie, &file);
    let unknown = "b2".repeat(16);
    let mut addresses = vec![
        "/files-view".to_string(),
        "/files-view/".to_string(),
        "/files-view/home/wc/x.css".to_string(),
        "/files-view/short/a.html".to_string(),
        format!("/files-view/{}/a.html", "c".repeat(33)),
        format!("/files-view/{}-/a.html", "d".repeat(31)),
    ];
    for t in [&token, &unknown] {
        addresses.push(format!("/files-view/{t}"));
        addresses.push(format!("/files-view/{t}/"));
    }
    for address in addresses {
        let r = view(&c, &address);
        assert_plain(&c, &r, 404, "Not found.", &address);
        assert!(!r.body.contains("the hub"), "{address}");
    }
}

#[test]
fn a_missing_file_or_a_folder_is_plain_text() {
    let (c, cookie) = core();
    let folder = c.home().join("folder");
    fs::create_dir_all(&folder).unwrap();
    let (_, missing) = preview(&c, &cookie, &c.home().join("missing.html"));
    assert_plain(&c, &view(&c, &missing), 404, "Not found.", "missing");
    let (_, folder) = preview(&c, &cookie, &folder);
    assert_plain(&c, &view(&c, &folder), 400, "That is not a file.", "folder");
}

#[test]
fn a_cookie_neither_helps_nor_hinders() {
    let (c, cookie) = core();
    let other = sign_in(&c);
    let file = c.home().join("a.html");
    write(&file, b"a");
    let (_, url) = preview(&c, &cookie, &file);
    for with in [&cookie, &other] {
        let r = c.req("GET", &url, &[("Cookie", with)], None);
        assert_eq!(r.status, 200, "{}", r.body);
        assert_eq!(r.body, "a");
    }
    // The device the token was issued to decides, whoever's cookie comes along.
    assert_eq!(
        post(&c, &[("Cookie", &cookie)], "/api/lock", "{}").status,
        204
    );
    let r = c.req("GET", &url, &[("Cookie", &other)], None);
    assert_plain(&c, &r, 403, EXPIRED, "the other device's cookie");
}

/// Machine `id` of `a`, connected straight to `b` (another core in this process), and spelling
/// its paths as this machine does, since `b` is this machine.
fn connect_like_here(a: &TestCore, id: &str, b: &TestCore) {
    let mut row = test_row(id);
    row.os = if windows() { "windows" } else { "linux" }.to_string();
    a.rt.block_on(
        a.machines()
            .connect_for_test(row, route_to(b.port, &b.token)),
    );
}

/// The token address of `path` on machine `id`.
fn remote_preview(c: &TestCore, cookie: &str, id: &str, path: &str) -> String {
    let r = issue(c, cookie, id, path);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["url"].as_str().unwrap().to_string()
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            out.push(u8::from_str_radix(&value[i + 1..i + 3], 16).unwrap());
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap()
}

#[test]
fn a_remote_machines_file_is_read_through_the_forward() {
    let (a, cookie) = core();
    let b = TestCore::start(&[]);
    let page = b.home().join("r").join("index.html");
    write(&page, b"<p>on b");
    write(&b.home().join("r").join("style.css"), b"p{}");
    connect_like_here(&a, "m1", &b);
    let url = remote_preview(&a, &cookie, "m1", &page.to_string_lossy());
    let r = view(&a, &url);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.body, "<p>on b");
    assert_eq!(r.header("content-type"), Some("text/html"));
    assert_eq!(r.header("set-cookie"), None);
    assert_view_headers(&a, &r, "the remote page");

    let css = format!("{}/style.css", url.rsplit_once('/').unwrap().0);
    let r = view(&a, &css);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.header("content-type"), Some("text/css"));
    assert_eq!(r.body, "p{}");
}

#[test]
fn the_remote_is_asked_for_its_raw_file_as_a_browsers_read() {
    let (a, cookie) = core();
    let remote = ok_remote(&a);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    let path = "/home/wc/a b/報告#1?.html";
    let url = remote_preview(&a, &cookie, "m1", path);
    assert_eq!(view(&a, &url).status, 200);
    let seen = remote.seen_at("/api/files/raw");
    assert_eq!(seen.len(), 1, "{seen:?}");
    let query = seen[0].query.as_deref().unwrap();
    assert_eq!(percent_decode(query.strip_prefix("path=").unwrap()), path);
    assert_eq!(seen[0].method, "GET");
    assert_eq!(seen[0].header("x-alweice-via"), Some("browser"));
    assert_eq!(
        seen[0].header("authorization"),
        Some(format!("Bearer {}", remote.token).as_str())
    );
    assert_eq!(seen[0].header("cookie"), None);
}

#[test]
fn the_remotes_policy_caching_and_cookies_are_replaced() {
    let (a, cookie) = core();
    let remote = fake_remote(
        &a,
        Arc::new(|_, _| Answer {
            status: 200,
            headers: vec![
                ("content-security-policy", "default-src 'none'".to_string()),
                ("cache-control", "max-age=60".to_string()),
                ("set-cookie", "x=1".to_string()),
                ("content-type", "text/html".to_string()),
            ],
            body: "<p>remote".to_string(),
        }),
    );
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    let url = remote_preview(&a, &cookie, "m1", "/home/wc/index.html");
    let r = view(&a, &url);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.body, "<p>remote");
    assert_eq!(r.header("content-type"), Some("text/html"));
    assert_eq!(r.header("set-cookie"), None);
    assert_view_headers(&a, &r, "the remote's answer");
}

#[test]
fn a_machine_gone_offline_after_the_token_says_so() {
    let (a, cookie) = core();
    let remote = ok_remote(&a);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    let url = remote_preview(&a, &cookie, "m1", "/home/wc/index.html");
    a.rt.block_on(
        a.machines()
            .disconnect(&"m1".to_string(), Reason::Disconnected),
    );
    let r = view(&a, &url);
    assert_eq!(r.status, 503, "{}", r.body);
    assert_eq!(r.code(), "MACHINE_OFFLINE");
    assert_view_headers(&a, &r, "offline");
}

const MARK: (&str, &str) = ("X-Alweice-Upload", "1");
const OCTETS: (&str, &str) = ("Content-Type", "application/octet-stream");

/// The start of a `PUT` whose body has `len` bytes.
fn put_head(c: &TestCore, path: &str, headers: &[(&str, &str)], len: usize) -> Vec<u8> {
    let mut head = format!(
        "PUT {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nContent-Length: {len}\r\n",
        c.port
    );
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    head.into_bytes()
}

fn put_text_to(c: &TestCore, path: &str, headers: &[(&str, &str)], body: &[u8]) -> Resp {
    let mut request = put_head(c, path, headers, body.len());
    request.extend_from_slice(body);
    common::raw(c.port, &request)
}

fn text_path(token: &str) -> String {
    format!("/api/files/view-text?token={token}")
}

/// Hands in `text` for the page of `token` as the web app does.
fn hand_in(c: &TestCore, cookie: &str, token: &str, text: &[u8]) -> Resp {
    let headers = [("Cookie", cookie), MARK, OCTETS];
    put_text_to(c, &text_path(token), &headers, text)
}

fn assert_handed_in(c: &TestCore, cookie: &str, token: &str, text: &[u8]) {
    let r = hand_in(c, cookie, token, text);
    assert_eq!(r.status, 204, "{}", r.body);
    assert_eq!(r.header("cache-control"), Some("no-store"));
}

fn assert_refused(r: &Resp, status: u16, code: &str, what: &str) {
    assert_eq!(r.status, status, "{what}: {}", r.body);
    assert_eq!(r.code(), code, "{what}");
}

/// `url` reads as `text`.
fn assert_shows(c: &TestCore, url: &str, text: &str, what: &str) {
    let r = view(c, url);
    assert_eq!(r.status, 200, "{what}: {}", r.body);
    assert_eq!(r.body, text, "{what}");
}

#[test]
fn a_preview_shows_the_text_handed_in() {
    let (c, cookie) = core();
    let dir = c.home().join("a b");
    let file = dir.join("報告.html");
    write(&file, b"<p>old</p>");
    write(&dir.join("style.css"), b"p{}");
    write(&dir.join("other.html"), b"<p>other</p>");
    let (token, url) = preview(&c, &cookie, &file);
    let before = view(&c, &url);
    assert_eq!(before.body, "<p>old</p>");

    let text = "<p>新的</p>";
    assert_handed_in(&c, &cookie, &token, text.as_bytes());
    let r = view(&c, &url);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.body, text);
    assert_eq!(r.header("content-type"), Some("text/html; charset=utf-8"));
    assert_view_headers(&c, &r, "the text");
    // Every header but those of the content itself is the one the file has.
    let common = |r: &Resp| {
        let mut headers: Vec<(String, String)> = r
            .headers
            .iter()
            .map(|(name, value)| (name.to_ascii_lowercase(), value.clone()))
            .filter(|(name, _)| !["content-type", "content-length", "date"].contains(&&**name))
            .collect();
        headers.sort();
        headers
    };
    assert_eq!(common(&r), common(&before));
    assert_eq!(r.header("x-content-type-options"), Some("nosniff"));
    let cors = |(name, _): &(String, String)| name.starts_with("access-control-");
    assert!(!common(&r).iter().any(cors), "{:?}", r.headers);
    assert_eq!(fs::read(&file).unwrap(), b"<p>old</p>");

    let folder = url.rsplit_once('/').unwrap().0;
    assert_shows(&c, &format!("{folder}/style.css"), "p{}", "style.css");
    let other = format!("{folder}/other.html");
    assert_shows(&c, &other, "<p>other</p>", "other.html");
}

#[test]
fn the_last_text_counts() {
    let (c, cookie) = core();
    let file = c.home().join("a.html");
    write(&file, b"disk");
    let (token, url) = preview(&c, &cookie, &file);
    for text in ["one", "two", ""] {
        assert_handed_in(&c, &cookie, &token, text.as_bytes());
        assert_shows(&c, &url, text, text);
    }
    let (_, again) = preview(&c, &cookie, &file);
    assert_shows(&c, &again, "disk", "a new token");
}

#[test]
fn only_the_device_that_asked_may_hand_in() {
    let (c, cookie) = core();
    let file = c.home().join("a.html");
    write(&file, b"disk");
    let (token, url) = preview(&c, &cookie, &file);
    let other = sign_in(&c);
    let r = hand_in(&c, &other, &token, b"new");
    assert_refused(&r, 404, "VIEW_TOKEN_GONE", "another device");
    let r = hand_in(&c, &cookie, &"0".repeat(32), b"new");
    assert_refused(&r, 404, "VIEW_TOKEN_GONE", "unknown");
    assert_shows(&c, &url, "disk", "after the refusals");

    c.clock.advance(121);
    let r = hand_in(&c, &cookie, &token, b"new");
    assert_refused(&r, 404, "VIEW_TOKEN_GONE", "expired");
}

#[test]
fn text_is_taken_from_a_browser_only() {
    let (c, cookie) = core();
    let file = c.home().join("a.html");
    write(&file, b"disk");
    let (token, url) = preview(&c, &cookie, &file);
    let path = text_path(&token);
    let bearer = c.bearer();
    let auth = ("Authorization", bearer.as_str());
    let r = put_text_to(&c, &path, &[auth, MARK, OCTETS], b"new");
    assert_refused(&r, 403, "BROWSER_ONLY", "the CLI token");
    let via = ("X-Alweice-Via", "browser");
    let r = put_text_to(&c, &path, &[auth, via, MARK, OCTETS], b"new");
    assert_refused(&r, 403, "BROWSER_ONLY", "the CLI token of another hub");
    let r = put_text_to(&c, &path, &[MARK, OCTETS], b"new");
    assert_eq!(r.status, 401, "{}", r.body);
    assert_shows(&c, &url, "disk", "after the refusals");

    let r = post(&c, &[("Cookie", &cookie)], "/api/lock", "{}");
    assert_eq!(r.status, 204, "{}", r.body);
    let r = hand_in(&c, &cookie, &token, b"new");
    assert_refused(&r, 423, "LOCKED", "locked");
}

#[test]
fn text_needs_its_headers() {
    let (c, cookie) = core();
    let file = c.home().join("a.html");
    write(&file, b"disk");
    let (token, url) = preview(&c, &cookie, &file);
    let path = text_path(&token);
    let signed_in = ("Cookie", cookie.as_str());
    let plain = ("Content-Type", "text/plain");
    let evil = ("Origin", "http://evil.example");
    let zero = ("X-Alweice-Upload", "0");
    for (headers, status, code, what) in [
        (vec![OCTETS], 415, "UNSUPPORTED_MEDIA_TYPE", "no mark"),
        (vec![zero, OCTETS], 415, "UNSUPPORTED_MEDIA_TYPE", "mark 0"),
        (
            vec![MARK, MARK, OCTETS],
            415,
            "UNSUPPORTED_MEDIA_TYPE",
            "two marks",
        ),
        (vec![MARK], 400, "BAD_REQUEST", "no type"),
        (vec![MARK, plain], 400, "BAD_REQUEST", "text/plain"),
        (vec![JSON], 400, "BAD_REQUEST", "JSON without the mark"),
        (vec![MARK, OCTETS, evil], 403, "CROSS_SITE", "another site"),
    ] {
        let mut headers = headers;
        headers.push(signed_in);
        let r = put_text_to(&c, &path, &headers, b"new");
        assert_refused(&r, status, code, what);
    }
    let bare = "/api/files/view-text";
    let r = put_text_to(&c, bare, &[signed_in, MARK, OCTETS], b"new");
    assert_refused(&r, 400, "BAD_REQUEST", "no token");
    assert_shows(&c, &url, "disk", "after the refusals");
}

#[test]
fn text_is_not_held_to_the_body_limit() {
    let (c, cookie) = core();
    let (token, url) = preview(&c, &cookie, &c.home().join("a.html"));
    let text = "x".repeat(200 * 1024);
    assert_handed_in(&c, &cookie, &token, text.as_bytes());
    let r = hand_in(&c, &cookie, &token, &vec![b'y'; 64 * 1024 * 1024 + 1]);
    assert_refused(&r, 413, "PAYLOAD_TOO_LARGE", "over 64 MiB");
    // Not `assert_shows`: a failure would print both texts.
    assert!(view(&c, &url).body == text);
}

#[test]
fn text_must_be_utf8() {
    let (c, cookie) = core();
    let (token, url) = preview(&c, &cookie, &c.home().join("a.html"));
    assert_handed_in(&c, &cookie, &token, b"kept");
    let r = hand_in(&c, &cookie, &token, b"\xb3\xf8");
    assert_refused(&r, 400, "BAD_REQUEST", "Big5");
    assert_shows(&c, &url, "kept", "after the refusal");
}

#[test]
fn text_that_stops_coming_is_refused() {
    let (mut c, _) = core();
    c.upload_idle = Some(Duration::from_secs(1));
    c.restart();
    let cookie = sign_in(&c);
    let (token, url) = preview(&c, &cookie, &c.home().join("a.html"));
    assert_handed_in(&c, &cookie, &token, b"kept");
    let headers = [("Cookie", cookie.as_str()), MARK, OCTETS];
    let mut request = put_head(&c, &text_path(&token), &headers, 1000);
    request.extend_from_slice(b"only this");
    let mut s = TcpStream::connect(("127.0.0.1", c.port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    s.write_all(&request).unwrap();
    let mut answer = Vec::new();
    let _ = s.read_to_end(&mut answer);
    let answer = String::from_utf8_lossy(&answer);
    assert!(answer.starts_with("HTTP/1.1 400"), "{answer}");
    assert!(answer.contains("\"FAILED\""), "{answer}");
    assert_shows(&c, &url, "kept", "after the refusal");
}

#[test]
fn a_renewed_token_keeps_its_text() {
    for (route, what) in [("/api/lock", "locked"), ("/api/auth/logout", "signed out")] {
        let (c, cookie) = core();
        let (token, url) = preview(&c, &cookie, &c.home().join("a.html"));
        assert_handed_in(&c, &cookie, &token, b"new");
        c.clock.advance(100);
        assert_eq!(renew(&c, &cookie, &token).status, 204);
        c.clock.advance(100);
        assert_shows(&c, &url, "new", "renewed");
        let r = post(&c, &[("Cookie", &cookie)], route, "{}");
        assert_eq!(r.status, 204, "{route}: {}", r.body);
        assert_plain(&c, &view(&c, &url), 403, EXPIRED, what);
    }
}

#[test]
fn a_remote_page_is_replaced_here() {
    let (a, cookie) = core();
    let remote = ok_remote(&a);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    let r = issue(&a, &cookie, "m1", "/home/wc/a b/報告.html");
    assert_eq!(r.status, 200, "{}", r.body);
    let v = r.json();
    let (token, url) = (v["token"].as_str().unwrap(), v["url"].as_str().unwrap());
    assert_handed_in(&a, &cookie, token, b"<p>new");
    let r = view(&a, url);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.body, "<p>new");
    assert_view_headers(&a, &r, "the text of a remote page");
    assert!(remote.seen_at("/api/files/raw").is_empty());

    let css = format!("{}/style.css", url.rsplit_once('/').unwrap().0);
    assert_eq!(view(&a, &css).status, 200);
    let seen = remote.seen_at("/api/files/raw");
    assert_eq!(seen.len(), 1, "{seen:?}");
    let query = seen[0].query.as_deref().unwrap();
    assert_eq!(percent_decode(query), "path=/home/wc/a b/style.css");
}
