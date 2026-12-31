#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::Path;

use common::machines::{connect_route, route_to, test_row};
use common::remote::ok_remote;
use common::{JSON, Resp, TestCore, sign_in};
use serde_json::json;

const HUB_PAGE: &str = "<!doctype html><title>the hub</title>";
const EXPIRED: &str = "This preview has expired. Close and reopen the file.";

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

fn preview(c: &TestCore, cookie: &str, path: &Path) -> (String, String) {
    let r = issue(c, cookie, "local", &path.to_string_lossy());
    assert_eq!(r.status, 200, "{}", r.body);
    let v = r.json();
    (
        v["token"].as_str().unwrap().to_string(),
        v["url"].as_str().unwrap().to_string(),
    )
}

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

fn view(c: &TestCore, url: &str) -> Resp {
    c.get(url)
}

fn policy(c: &TestCore) -> String {
    let host = format!("127.0.0.1:{}", c.port);
    format!(
        "sandbox allow-scripts allow-popups allow-popups-to-escape-sandbox; \
         default-src * data: blob: 'unsafe-inline' 'unsafe-eval'; \
         frame-ancestors http://{host} https://{host}"
    )
}

fn assert_view_headers(c: &TestCore, r: &Resp, what: &str) {
    assert_eq!(r.all("content-security-policy"), [policy(c)], "{what}");
    assert_eq!(r.all("cache-control"), ["no-store"], "{what}");
    assert_eq!(r.header("referrer-policy"), Some("no-referrer"), "{what}");
    assert_eq!(r.header("access-control-allow-origin"), None, "{what}");
}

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
    assert_eq!(
        post(&c, &[("Cookie", &cookie)], "/api/lock", "{}").status,
        204
    );
    let r = c.req("GET", &url, &[("Cookie", &other)], None);
    assert_plain(&c, &r, 403, EXPIRED, "the other device's cookie");
}

fn connect_like_here(a: &TestCore, id: &str, b: &TestCore) {
    let mut row = test_row(id);
    row.os = if windows() { "windows" } else { "linux" }.to_string();
    a.rt.block_on(
        a.machines()
            .connect_for_test(row, route_to(b.port, &b.token)),
    );
}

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

const MARK: (&str, &str) = ("X-Alweice-Upload", "1");
const OCTETS: (&str, &str) = ("Content-Type", "application/octet-stream");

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

fn assert_shows(c: &TestCore, url: &str, text: &str, what: &str) {
    let r = view(c, url);
    assert_eq!(r.status, 200, "{what}: {}", r.body);
    assert_eq!(r.body, text, "{what}");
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
fn text_must_be_utf8() {
    let (c, cookie) = core();
    let (token, url) = preview(&c, &cookie, &c.home().join("a.html"));
    assert_handed_in(&c, &cookie, &token, b"kept");
    let r = hand_in(&c, &cookie, &token, b"\xb3\xf8");
    assert_refused(&r, 400, "BAD_REQUEST", "Big5");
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
