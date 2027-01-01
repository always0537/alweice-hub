#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::Path;

use common::machines::{route_to, test_row};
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

fn preview(c: &TestCore, cookie: &str, path: &Path) -> (String, String) {
    let r = issue(c, cookie, "local", &path.to_string_lossy());
    assert_eq!(r.status, 200, "{}", r.body);
    let v = r.json();
    (
        v["token"].as_str().unwrap().to_string(),
        v["url"].as_str().unwrap().to_string(),
    )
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
