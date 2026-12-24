//! Uploading files (PRD-38) over real HTTP, through the whole router: the check before an
//! upload (`/api/files/upload/plan`), the streamed upload of one file (`/api/files/upload`),
//! and an upload forwarded to another machine.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream};
use std::path::Path;
use std::time::{Duration, Instant};

use std::sync::Arc;

use common::machines::{connect_route, connect_to, eventually, route_to};
use common::remote::{Answer, FakeRemote, fake_remote, ok_remote};
use common::{JSON, Resp, TestCore, sign_in};
use hub_core::machines::{MachineState, Reason};
use serde_json::{Value, json};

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

/// `/api/files/upload?path=<path>&<query>`.
fn upload_url(path: &Path, query: &str) -> String {
    format!(
        "/api/files/upload?path={}&{query}",
        encode(&path.to_string_lossy())
    )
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

/// The part files in `dir`.
fn part_files(dir: &Path) -> Vec<String> {
    fs::read_dir(dir)
        .map(|entries| {
            entries
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .filter(|n| n.contains(".alweice-part-"))
                .collect()
        })
        .unwrap_or_default()
}

/// 1 MiB and one byte, with NULs and bytes that are not UTF-8.
fn binary() -> Vec<u8> {
    (0..(1 << 20) + 1).map(|i| (i % 256) as u8).collect()
}

#[test]
fn an_upload_is_not_held_to_the_body_limit() {
    let (c, cookie) = core();
    let body = vec![b'x'; 200 * 1024];
    let path = c.home().join("big.bin");
    let r = put(&c, &cookie, &upload_url(&path, "conflict=fail"), &body);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(fs::read(&path).unwrap(), body);
}

#[test]
fn an_upload_is_written_byte_for_byte() {
    let (c, cookie) = core();
    let up = c.home().join("up");
    fs::create_dir_all(&up).unwrap();
    let path = up.join("data.bin");
    let body = binary();
    let r = put(&c, &cookie, &upload_url(&path, "conflict=fail"), &body);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json(), json!({"path": normalized(&c, &path)}));
    assert_eq!(r.header("cache-control"), Some("no-store"));
    assert!(fs::read(&path).unwrap() == body);
    assert_eq!(part_files(&up), Vec::<String>::new());
}

#[test]
fn an_upload_makes_its_folders() {
    let (c, cookie) = core();
    let path = c.home().join("new").join("a").join("b").join("c.txt");
    let r = put(&c, &cookie, &upload_url(&path, "conflict=fail"), b"c");
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(fs::read(&path).unwrap(), b"c");

    let empty = c.home().join("new").join("empty");
    let url = upload_url(&empty, "conflict=fail&dir=1");
    for _ in 0..2 {
        let r = put(&c, &cookie, &url, b"");
        assert_eq!(r.status, 200, "{}", r.body);
        assert_eq!(r.json(), json!({"path": normalized(&c, &empty)}));
        assert!(empty.is_dir());
    }
}

fn trash_items(c: &TestCore, cookie: &str) -> Vec<Value> {
    let r = c.req("GET", "/api/files/trash", &[("Cookie", cookie)], None);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["items"].as_array().unwrap().clone()
}

#[test]
fn a_taken_name_fails_keeps_both_or_replaces() {
    let (c, cookie) = core();
    let home = c.home();
    let x = home.join("x.txt");
    fs::write(&x, b"old").unwrap();

    let r = put(&c, &cookie, &upload_url(&x, "conflict=fail"), b"new");
    assert_error(&r, 409, "SKIPPED_NEW_CONFLICT");
    assert_eq!(fs::read(&x).unwrap(), b"old");
    assert_eq!(part_files(&home), Vec::<String>::new());

    let r = put(&c, &cookie, &upload_url(&x, "conflict=keep"), b"new");
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(
        r.json(),
        json!({"path": normalized(&c, &home.join("x (1).txt"))})
    );
    assert_eq!(fs::read(&x).unwrap(), b"old");
    assert_eq!(fs::read(home.join("x (1).txt")).unwrap(), b"new");

    let r = put(&c, &cookie, &upload_url(&x, "conflict=replace"), b"newer");
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json(), json!({"path": normalized(&c, &x)}));
    assert_eq!(fs::read(&x).unwrap(), b"newer");
    let items = trash_items(&c, &cookie);
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(items[0]["reason"], "replaced");
    assert_eq!(part_files(&home), Vec::<String>::new());
}

#[test]
fn a_folder_meeting_a_file_is_kept_beside_it_or_replaces_it() {
    let (c, cookie) = core();
    let d = c.home().join("d");
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join("shots"), b"a file").unwrap();

    let r = put(
        &c,
        &cookie,
        &upload_url(&d.join("shots").join("a.png"), "conflict=fail"),
        b"png",
    );
    assert_error(&r, 409, "SKIPPED_NEW_CONFLICT");

    let r = put(
        &c,
        &cookie,
        &upload_url(&d.join("shots").join("a.png"), "conflict=keep"),
        b"png",
    );
    assert_eq!(r.status, 200, "{}", r.body);
    let kept = d.join("shots (1)");
    assert_eq!(
        r.json(),
        json!({
            "path": normalized(&c, &kept.join("a.png")),
            "dirRenamed": {"from": normalized(&c, &d.join("shots")), "to": normalized(&c, &kept)},
        })
    );
    assert_eq!(fs::read(d.join("shots")).unwrap(), b"a file");
    assert_eq!(fs::read(kept.join("a.png")).unwrap(), b"png");

    let d2 = c.home().join("d2");
    fs::create_dir_all(&d2).unwrap();
    fs::write(d2.join("shots"), b"a file").unwrap();
    let path = d2.join("shots").join("a.png");
    let r = put(&c, &cookie, &upload_url(&path, "conflict=replace"), b"png");
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json(), json!({"path": normalized(&c, &path)}));
    assert_eq!(fs::read(&path).unwrap(), b"png");
    let items = trash_items(&c, &cookie);
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(items[0]["reason"], "replaced");
}

#[test]
fn an_empty_folder_meeting_a_file() {
    let (c, cookie) = core();
    let home = c.home();
    fs::write(home.join("e"), b"a file").unwrap();
    let r = put(
        &c,
        &cookie,
        &upload_url(&home.join("e"), "conflict=fail&dir=1"),
        b"",
    );
    assert_error(&r, 409, "SKIPPED_NEW_CONFLICT");
    let r = put(
        &c,
        &cookie,
        &upload_url(&home.join("e"), "conflict=keep&dir=1"),
        b"",
    );
    assert_eq!(r.status, 200, "{}", r.body);
    let kept = normalized(&c, &home.join("e (1)"));
    assert_eq!(
        r.json(),
        json!({"path": kept, "dirRenamed": {"from": normalized(&c, &home.join("e")), "to": kept}})
    );
    assert!(home.join("e (1)").is_dir());
    let r = put(
        &c,
        &cookie,
        &upload_url(&home.join("e"), "conflict=replace&dir=1"),
        b"",
    );
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(home.join("e").is_dir());
}

/// Sends the head of an upload of `len` bytes and only `sent` of them; the connection stays open.
fn partial(c: &TestCore, cookie: &str, url: &str, len: usize, sent: &[u8]) -> TcpStream {
    let cookie = format!("Cookie: {cookie}");
    let len = format!("Content-Length: {len}");
    let mut s = TcpStream::connect(("127.0.0.1", c.port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    s.write_all(&upload_request(c, url, &[&cookie, OCTETS, &len], sent))
        .unwrap();
    s
}

fn read_all(s: &mut TcpStream) -> String {
    let mut buf = Vec::new();
    let _ = s.read_to_end(&mut buf);
    String::from_utf8_lossy(&buf).into_owned()
}

#[test]
fn an_upload_cut_short_leaves_nothing() {
    let (c, cookie) = core();
    let up = c.home().join("up");
    fs::create_dir_all(&up).unwrap();
    let path = up.join("short.bin");
    let url = upload_url(&path, "conflict=fail");

    let mut s = partial(&c, &cookie, &url, 1000, &[7u8; 10]);
    s.shutdown(Shutdown::Write).unwrap();
    let answer = read_all(&mut s);
    if !answer.is_empty() {
        assert!(answer.starts_with("HTTP/1.1 400"), "{answer}");
        assert!(answer.contains("\"FAILED\""), "{answer}");
    }
    assert!(!path.exists());
    assert_eq!(part_files(&up), Vec::<String>::new());

    let s = partial(&c, &cookie, &url, 1000, &[7u8; 10]);
    eventually(Duration::from_secs(10), "a part file is there", || {
        !part_files(&up).is_empty()
    });
    drop(s);
    eventually(Duration::from_secs(10), "the part file goes", || {
        part_files(&up).is_empty()
    });
    assert!(!path.exists());
}

#[test]
fn an_upload_that_goes_quiet_is_stopped() {
    let (mut c, _) = core();
    c.upload_idle = Some(Duration::from_secs(1));
    c.restart();
    let cookie = sign_in(&c);
    let up = c.home().join("up");
    fs::create_dir_all(&up).unwrap();
    let path = up.join("quiet.bin");

    let start = Instant::now();
    let mut s = partial(
        &c,
        &cookie,
        &upload_url(&path, "conflict=fail"),
        1000,
        &[7u8; 10],
    );
    let answer = read_all(&mut s);
    assert!(
        start.elapsed() < Duration::from_secs(3),
        "{:?}",
        start.elapsed()
    );
    assert!(answer.starts_with("HTTP/1.1 400"), "{answer}");
    assert!(answer.contains("The upload stopped."), "{answer}");
    assert!(!path.exists());
    assert_eq!(part_files(&up), Vec::<String>::new());
}

#[test]
fn a_throttled_upload_takes_its_time() {
    let (mut c, _) = core();
    c.upload_throttle = Some(100_000);
    c.restart();
    let cookie = sign_in(&c);
    let path = c.home().join("slow.bin");
    let body: Vec<u8> = (0..300_000).map(|i| (i % 251) as u8).collect();
    let start = Instant::now();
    let r = put(&c, &cookie, &upload_url(&path, "conflict=fail"), &body);
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(
        start.elapsed() >= Duration::from_secs(2),
        "{:?}",
        start.elapsed()
    );
    assert!(fs::read(&path).unwrap() == body);
}

#[test]
fn an_unthrottled_upload_is_quick() {
    let (c, cookie) = core();
    let path = c.home().join("quick.bin");
    let body = vec![1u8; 300_000];
    let start = Instant::now();
    let r = put(&c, &cookie, &upload_url(&path, "conflict=fail"), &body);
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(
        start.elapsed() < Duration::from_secs(2),
        "{:?}",
        start.elapsed()
    );
}

#[test]
fn upload_request_errors() {
    let (c, cookie) = core();
    let home = c.home();
    let ok = upload_url(&home.join("x.txt"), "conflict=fail");
    let auth = format!("Cookie: {cookie}");

    let chunked = upload_request(
        &c,
        &ok,
        &[&auth, OCTETS, "Transfer-Encoding: chunked"],
        b"3\r\nabc\r\n0\r\n\r\n",
    );
    assert_error(&common::raw(c.port, &chunked), 400, "BAD_REQUEST");
    let text = upload_request(
        &c,
        &ok,
        &[&auth, "Content-Type: text/plain", "Content-Length: 3"],
        b"abc",
    );
    assert_error(&common::raw(c.port, &text), 400, "BAD_REQUEST");
    for query in ["", "conflict=", "conflict=maybe", "conflict=fail&dir=2"] {
        let r = put(&c, &cookie, &upload_url(&home.join("x.txt"), query), b"abc");
        assert_error(&r, 400, "BAD_REQUEST");
    }
    let r = put(
        &c,
        &cookie,
        &upload_url(&home.join("d"), "conflict=fail&dir=1"),
        b"abc",
    );
    assert_error(&r, 400, "BAD_REQUEST");
    let r = put(&c, &cookie, "/api/files/upload?conflict=fail", b"abc");
    assert_error(&r, 400, "BAD_REQUEST");
    let r = put(
        &c,
        &cookie,
        &upload_url(Path::new("up/x.txt"), "conflict=fail"),
        b"abc",
    );
    assert_error(&r, 400, "DIR_NOT_ABSOLUTE");
    for locked in [
        c.data_dir().join("x.txt"),
        c.data_dir().join("new").join("sub").join("x.txt"),
    ] {
        let r = put(&c, &cookie, &upload_url(&locked, "conflict=fail"), b"abc");
        assert_error(&r, 403, "PATH_LOCKED");
        assert!(!locked.exists());
    }
    assert!(!c.data_dir().join("new").exists());
    assert!(!home.join("x.txt").exists());
    assert!(!home.join("d").exists());
}

#[cfg(unix)]
#[test]
fn an_upload_into_a_read_only_folder_is_permission_denied() {
    use std::os::unix::fs::PermissionsExt;
    let (c, cookie) = core();
    let ro = c.home().join("ro");
    fs::create_dir_all(&ro).unwrap();
    fs::set_permissions(&ro, fs::Permissions::from_mode(0o555)).unwrap();
    let r = put(
        &c,
        &cookie,
        &upload_url(&ro.join("x.txt"), "conflict=fail"),
        b"abc",
    );
    fs::set_permissions(&ro, fs::Permissions::from_mode(0o755)).unwrap();
    assert_error(&r, 400, "PERMISSION_DENIED");
    assert_eq!(part_files(&ro), Vec::<String>::new());
}

#[cfg(windows)]
#[test]
fn an_upload_to_a_reserved_name_is_refused() {
    let (c, cookie) = core();
    let path = c.home().join("up").join("CON");
    let r = put(&c, &cookie, &upload_url(&path, "conflict=fail"), b"abc");
    assert_error(&r, 400, "NAME_RESERVED");
    assert!(!c.home().join("up").exists());
}

#[test]
fn uploads_take_a_signed_in_browser() {
    let (c, cookie) = core();
    let home = c.home();
    let path = home.join("x.txt");
    let url = upload_url(&path, "conflict=fail");
    let plan_body = json!({"dest": home.to_string_lossy(), "items": []}).to_string();

    let bearer = format!("Authorization: {}", c.bearer());
    assert_error(&put_as(&c, &bearer, &url, b"abc"), 403, "BROWSER_ONLY");
    let r = c.req(
        "POST",
        "/api/files/upload/plan",
        &[("Authorization", &c.bearer()), JSON],
        Some(&plan_body),
    );
    assert_error(&r, 403, "BROWSER_ONLY");

    assert_eq!(put_as(&c, "X-Nothing: 1", &url, b"abc").status, 401);
    let r = c.req("POST", "/api/files/upload/plan", &[JSON], Some(&plan_body));
    assert_eq!(r.status, 401, "{}", r.body);

    let r = c.req("POST", "/api/lock", &[("Cookie", &cookie), JSON], None);
    assert_eq!(r.status, 204, "{}", r.body);
    assert_error(&put(&c, &cookie, &url, b"abc"), 423, "LOCKED");
    let r = c.req(
        "POST",
        "/api/files/upload/plan",
        &[("Cookie", &cookie), JSON],
        Some(&plan_body),
    );
    assert_error(&r, 423, "LOCKED");
    assert!(!path.exists());
}

fn plan(c: &TestCore, cookie: &str, dest: &Path, items: Value) -> Resp {
    let body = json!({"dest": dest.to_string_lossy(), "items": items}).to_string();
    c.req(
        "POST",
        "/api/files/upload/plan",
        &[("Cookie", cookie), JSON],
        Some(&body),
    )
}

#[test]
fn a_plan_names_targets_and_conflicts_and_creates_nothing() {
    let (c, cookie) = core();
    let dest = c.home().join("dest");
    fs::create_dir_all(dest.join("shots")).unwrap();
    fs::write(dest.join("shots").join("a_b.png"), b"old").unwrap();
    let r = plan(
        &c,
        &cookie,
        &dest,
        json!([
            {"rel": "shots/a:b.png", "kind": "file", "size": 1024},
            {"rel": "shots/c.png", "kind": "file", "size": 1},
            {"rel": "empty", "kind": "dir", "size": 0},
        ]),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.header("cache-control"), Some("no-store"));
    let body = r.json();
    #[cfg(windows)]
    {
        assert_eq!(
            body["items"][0],
            json!({"rel": "shots/a:b.png", "target": "shots/a_b.png", "renamed": true})
        );
        assert_eq!(
            body["conflicts"],
            json!([{"rel": "shots/a_b.png", "existing": "file", "incoming": "file"}])
        );
    }
    #[cfg(not(windows))]
    {
        assert_eq!(
            body["items"][0],
            json!({"rel": "shots/a:b.png", "target": "shots/a:b.png", "renamed": false})
        );
        assert_eq!(body["conflicts"], json!([]));
    }
    assert_eq!(
        body["items"][1],
        json!({"rel": "shots/c.png", "target": "shots/c.png", "renamed": false})
    );
    assert_eq!(
        body["items"][2],
        json!({"rel": "empty", "target": "empty", "renamed": false})
    );
    assert!(!dest.join("empty").exists());
    assert!(!dest.join("shots").join("c.png").exists());
}

#[test]
fn a_folder_meeting_a_file_is_one_conflict() {
    let (c, cookie) = core();
    let dest = c.home().join("dest");
    fs::create_dir_all(&dest).unwrap();
    fs::write(dest.join("shots"), b"a file").unwrap();
    let r = plan(
        &c,
        &cookie,
        &dest,
        json!([
            {"rel": "shots/a.png", "kind": "file", "size": 1},
            {"rel": "shots/b/c.png", "kind": "file", "size": 1},
        ]),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(
        r.json()["conflicts"],
        json!([{"rel": "shots", "existing": "file", "incoming": "dir"}])
    );
}

#[cfg(windows)]
#[test]
fn a_plan_renames_a_reserved_folder_name() {
    let (c, cookie) = core();
    let dest = c.home().join("dest");
    fs::create_dir_all(&dest).unwrap();
    let r = plan(
        &c,
        &cookie,
        &dest,
        json!([{"rel": "CON/x.txt", "kind": "file", "size": 1}]),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["items"][0]["target"], "CON_/x.txt");
    assert_eq!(r.json()["items"][0]["renamed"], true);
}

#[test]
fn plan_errors() {
    let (c, cookie) = core();
    let one = || json!([{"rel": "a.txt", "kind": "file", "size": 1}]);
    assert_error(&plan(&c, &cookie, &c.data_dir(), one()), 403, "PATH_LOCKED");
    assert_error(
        &plan(&c, &cookie, &c.home().join("missing"), one()),
        404,
        "DIR_NOT_FOUND",
    );
    fs::write(c.home().join("f.txt"), b"x").unwrap();
    assert_error(
        &plan(&c, &cookie, &c.home().join("f.txt"), one()),
        400,
        "NOT_A_DIR",
    );
    for rel in ["a//b", "../x", "a/./b", ""] {
        let r = plan(
            &c,
            &cookie,
            &c.home(),
            json!([{"rel": rel, "kind": "file", "size": 1}]),
        );
        assert_error(&r, 400, "BAD_REQUEST");
    }
    let r = plan(
        &c,
        &cookie,
        &c.home(),
        json!([{"rel": "a", "kind": "link", "size": 1}]),
    );
    assert_error(&r, 400, "BAD_REQUEST");
    let many: Vec<Value> = (0..5001)
        .map(|i| json!({"rel": format!("f{i}.txt"), "kind": "file", "size": 1}))
        .collect();
    let r = plan(&c, &cookie, &c.home(), Value::Array(many));
    assert_error(&r, 413, "PAYLOAD_TOO_LARGE");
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
