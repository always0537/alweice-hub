#![cfg(feature = "testing")]

mod common;

use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::machines::{browser, eventually};
use common::{JSON, Resp, TestCore, sign_in};
use serde_json::{Value, json};

const CHECK: &str = "/api/files/transfer/check";
const PART: &str = "/api/files/transfer/part";
const ID: &str = "01JF0000000000000000000000-17";
const OCTETS: &str = "Content-Type: application/octet-stream";

fn core() -> (TestCore, String) {
    let c = common::start();
    c.set_password(common::live::PASSWORD);
    let cookie = sign_in(&c);
    (c, cookie)
}

fn assert_error(r: &Resp, status: u16, code: &str) {
    assert_eq!(r.status, status, "{}", r.body);
    assert_eq!(r.code(), code, "{}", r.body);
}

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

fn post(c: &TestCore, cookie: &str, path: &str, body: &Value) -> Resp {
    browser(c, cookie, "POST", path, Some(&body.to_string()))
}

fn check(c: &TestCore, cookie: &str, dest: &Path, items: Value) -> Resp {
    post(
        c,
        cookie,
        CHECK,
        &json!({"dest": dest.to_string_lossy(), "items": items}),
    )
}

fn part_url(id: &str, dest: &Path, more: &str) -> String {
    let mut url = format!(
        "{PART}?id={}&dest={}",
        encode(id),
        encode(&dest.to_string_lossy())
    );
    if !more.is_empty() {
        url.push('&');
        url.push_str(more);
    }
    url
}

fn get_part(c: &TestCore, cookie: &str, id: &str, dest: &Path) -> Resp {
    browser(c, cookie, "GET", &part_url(id, dest, ""), None)
}

fn put_request(c: &TestCore, url: &str, headers: &[&str], body: &[u8]) -> Vec<u8> {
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

fn put_as(c: &TestCore, auth: &str, url: &str, body: &[u8]) -> Resp {
    let len = format!("Content-Length: {}", body.len());
    common::raw(c.port, &put_request(c, url, &[auth, OCTETS, &len], body))
}

fn put(c: &TestCore, cookie: &str, url: &str, body: &[u8]) -> Resp {
    put_as(c, &format!("Cookie: {cookie}"), url, body)
}

fn put_part(c: &TestCore, cookie: &str, dest: &Path, offset: u64, body: &[u8]) -> Resp {
    put(
        c,
        cookie,
        &part_url(ID, dest, &format!("offset={offset}")),
        body,
    )
}

fn part_of(id: &str, dest: &Path) -> PathBuf {
    let name = dest.file_name().unwrap().to_string_lossy();
    dest.parent()
        .unwrap()
        .join(format!(".{name}.alweice-part-{id}"))
}

fn partial(c: &TestCore, cookie: &str, url: &str, len: usize, sent: &[u8]) -> TcpStream {
    let cookie = format!("Cookie: {cookie}");
    let len = format!("Content-Length: {len}");
    let mut s = TcpStream::connect(("127.0.0.1", c.port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    s.write_all(&put_request(c, url, &[&cookie, OCTETS, &len], sent))
        .unwrap();
    s
}

fn read_all(s: &mut TcpStream) -> String {
    let mut buf = Vec::new();
    let _ = s.read_to_end(&mut buf);
    String::from_utf8_lossy(&buf).into_owned()
}

fn bytes(from: usize, len: usize) -> Vec<u8> {
    (from..from + len).map(|i| (i % 251) as u8).collect()
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn a_link_meeting_a_file_is_a_conflict_of_files() {
    let (c, cookie) = core();
    let dest = c.home().join("in");
    fs::create_dir_all(&dest).unwrap();
    fs::write(dest.join("l"), b"old").unwrap();
    let r = check(&c, &cookie, &dest, json!([{"rel": "l", "kind": "link"}]));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(
        r.json()["conflicts"],
        json!([{"rel": "l", "existing": "file", "incoming": "file"}])
    );
}

#[test]
fn a_cut_connection_keeps_what_was_written() {
    let (mut c, cookie) = core();
    let dest = c.home().join("in").join("f.bin");
    let part = part_of(ID, &dest);
    let url = part_url(ID, &dest, "offset=0");
    let s = partial(&c, &cookie, &url, 1_000_000, &bytes(0, 10_000));
    drop(s);
    eventually(
        Duration::from_secs(10),
        "the part has the bytes sent",
        || fs::metadata(&part).is_ok_and(|m| m.len() == 10_000),
    );
    let r = get_part(&c, &cookie, ID, &dest);
    assert_eq!(r.json(), json!({"length": 10_000}));
    assert!(fs::read(&part).unwrap() == bytes(0, 10_000));

    c.base_hooks_mut().upload_idle = Some(Duration::from_secs(1));
    c.restart();
    let cookie = sign_in(&c);
    let quiet = c.home().join("in").join("quiet.bin");
    let mut s = partial(
        &c,
        &cookie,
        &part_url(ID, &quiet, "offset=0"),
        1000,
        &[7u8; 10],
    );
    eventually(
        Duration::from_secs(10),
        "the part has the bytes sent",
        || fs::metadata(part_of(ID, &quiet)).is_ok_and(|m| m.len() == 10),
    );
    let start = Instant::now();
    read_all(&mut s);
    assert!(
        start.elapsed() < Duration::from_secs(3),
        "{:?}",
        start.elapsed()
    );
    assert_eq!(fs::read(part_of(ID, &quiet)).unwrap(), [7u8; 10]);
}

#[test]
fn a_part_with_a_bad_id_or_destination_is_refused() {
    let (c, cookie) = core();
    let dest = c.home().join("in").join("f.bin");
    for id in ["../x", "abc-1", "01JF0000000000000000000000"] {
        assert_error(&get_part(&c, &cookie, id, &dest), 400, "BAD_REQUEST");
        let url = part_url(id, &dest, "offset=0");
        assert_error(&put(&c, &cookie, &url, b"abc"), 400, "BAD_REQUEST");
    }
    assert_error(
        &get_part(&c, &cookie, ID, Path::new("in/f.bin")),
        400,
        "BAD_REQUEST",
    );
    for url in [
        format!("{PART}?id={ID}&offset=0"),
        part_url(ID, &dest, "offset=-1"),
        part_url(ID, &dest, ""),
    ] {
        assert_error(&put(&c, &cookie, &url, b"abc"), 400, "BAD_REQUEST");
    }
    for locked in [
        c.data_dir().join("f.bin"),
        c.data_dir().join("new").join("sub").join("f.bin"),
    ] {
        assert_error(&get_part(&c, &cookie, ID, &locked), 403, "PATH_LOCKED");
        let r = put(&c, &cookie, &part_url(ID, &locked, "offset=0"), b"abc");
        assert_error(&r, 403, "PATH_LOCKED");
    }
    assert!(!c.data_dir().join("new").exists());
    assert!(!dest.parent().unwrap().exists());
}

#[test]
fn a_part_needs_the_upload_headers() {
    let (c, cookie) = core();
    let dest = c.home().join("f.bin");
    let url = part_url(ID, &dest, "offset=0");
    let request = format!(
        "PUT {url} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\n\
         X-Alweice-Upload: 1\r\nCookie: {cookie}\r\nContent-Type: text/plain\r\n\
         Content-Length: 3\r\nConnection: close\r\n\r\nabc",
        port = c.port
    );
    assert_error(&common::raw(c.port, request.as_bytes()), 400, "BAD_REQUEST");
    let request = format!(
        "PUT {url} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\n\
         Cookie: {cookie}\r\nContent-Type: application/octet-stream\r\n\
         Content-Length: 3\r\nConnection: close\r\n\r\nabc",
        port = c.port
    );
    let r = common::raw(c.port, request.as_bytes());
    assert_error(&r, 415, "UNSUPPORTED_MEDIA_TYPE");
    assert!(!part_of(ID, &dest).exists());
}

#[test]
fn a_part_is_not_held_to_the_body_limit() {
    let (c, cookie) = core();
    let dest = c.home().join("f.bin");
    let body = bytes(0, 300 * 1024);
    let r = put_part(&c, &cookie, &dest, 0, &body);
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(fs::read(part_of(ID, &dest)).unwrap() == body);
}

fn assert_browser_only(c: &TestCore, cookie: &str, method: &str, path: &str, body: &[u8]) {
    let bearer = c.bearer();
    let origin = common::origin(c);
    let len = body.len().to_string();
    let content_type = if method == "PUT" {
        "application/octet-stream"
    } else {
        "application/json"
    };
    let send = |auth: &[(&str, &str)]| {
        let mut headers: Vec<(&str, &str)> = auth.to_vec();
        headers.extend([
            ("Origin", origin.as_str()),
            ("Content-Type", content_type),
            ("X-Alweice-Upload", "1"),
            ("Content-Length", len.as_str()),
        ]);
        let mut request = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n", c.port);
        for (k, v) in headers {
            request.push_str(&format!("{k}: {v}\r\n"));
        }
        request.push_str("Connection: close\r\n\r\n");
        let mut request = request.into_bytes();
        request.extend_from_slice(body);
        common::raw(c.port, &request)
    };
    let r = send(&[("Authorization", &bearer)]);
    assert_error(&r, 403, "BROWSER_ONLY");
    let r = send(&[("Authorization", &bearer), ("X-Alweice-Via", "browser")]);
    assert!(r.status < 300, "{} {path}: {}", r.status, r.body);
    assert_eq!(send(&[]).status, 401, "{path}");
    let r = c.req("POST", "/api/lock", &[("Cookie", cookie), JSON], None);
    assert_eq!(r.status, 204, "{}", r.body);
    assert_error(&send(&[("Cookie", cookie)]), 423, "LOCKED");
}

#[test]
fn checks_and_parts_take_a_signed_in_browser() {
    let (c, _) = core();
    let dest = c.home().join("in");
    fs::create_dir_all(&dest).unwrap();
    let file = dest.join("f.bin");
    let body = json!({"dest": dest.to_string_lossy(), "items": []}).to_string();

    let cookie = sign_in(&c);
    assert_browser_only(&c, &cookie, "POST", CHECK, body.as_bytes());
    let cookie = sign_in(&c);
    assert_browser_only(&c, &cookie, "GET", &part_url(ID, &file, ""), b"");
    let part = part_of(ID, &file);
    let cookie = sign_in(&c);
    assert_browser_only(&c, &cookie, "PUT", &part_url(ID, &file, "offset=0"), b"abc");
    assert_eq!(fs::read(&part).unwrap(), b"abc");
}

const FINISH: &str = "/api/files/transfer/finish";
const MTIME: i64 = 1_766_205_600_000;

fn normalized(c: &TestCore, path: &Path) -> String {
    hub_platform::normalize_dir(&path.to_string_lossy(), &c.home())
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

fn sha256(data: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn mtime_secs(path: &Path) -> u64 {
    fs::symlink_metadata(path)
        .unwrap()
        .modified()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn file_finish(id: &str, dest: &Path, data: &[u8], conflict: &str) -> Value {
    json!({
        "id": id, "dest": dest.to_string_lossy(), "kind": "file", "size": data.len(),
        "sha256": sha256(data), "mtime": MTIME, "mode": 493, "conflict": conflict,
    })
}

fn finish(c: &TestCore, cookie: &str, body: &Value) -> Resp {
    post(c, cookie, FINISH, body)
}

fn write_part(c: &TestCore, cookie: &str, id: &str, dest: &Path, data: &[u8]) {
    let r = put(c, cookie, &part_url(id, dest, "offset=0"), data);
    assert_eq!(r.status, 200, "{}", r.body);
}

fn placed_row(c: &TestCore, id: &str) -> Option<(String, String)> {
    c.db()
        .query_row(
            "SELECT path, sha256 FROM transfer_placed WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok()
}

fn trash_items(c: &TestCore, cookie: &str) -> Vec<Value> {
    let r = c.req("GET", "/api/files/trash", &[("Cookie", cookie)], None);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["items"].as_array().unwrap().clone()
}

#[test]
fn a_whole_file_is_put_at_its_name() {
    let (c, cookie) = core();
    let dest = c.home().join("in").join("f.bin");
    let data = bytes(0, (1 << 20) + 1);
    write_part(&c, &cookie, ID, &dest, &data);
    let r = finish(&c, &cookie, &file_finish(ID, &dest, &data, "fail"));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json(), json!({"path": normalized(&c, &dest)}));
    assert!(fs::read(&dest).unwrap() == data);
    assert_eq!(mtime_secs(&dest), (MTIME / 1000) as u64);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&dest).unwrap().permissions().mode() & 0o7777;
        assert_eq!(mode, 0o755);
    }
    assert!(!part_of(ID, &dest).exists());
    assert_eq!(
        placed_row(&c, ID),
        Some((normalized(&c, &dest), sha256(&data)))
    );
}

#[test]
fn a_file_whose_hash_is_wrong_is_dropped() {
    let (c, cookie) = core();
    let dest = c.home().join("in").join("f.bin");
    let data = bytes(0, 1000);
    write_part(&c, &cookie, ID, &dest, &data);
    let mut body = file_finish(ID, &dest, &data, "fail");
    body["sha256"] = json!(sha256(b"something else"));
    assert_error(&finish(&c, &cookie, &body), 409, "HASH_MISMATCH");
    assert!(!part_of(ID, &dest).exists());
    assert!(!dest.exists());
    assert_eq!(placed_row(&c, ID), None);
}

#[test]
fn a_part_missing_or_not_its_size_is_a_mismatch() {
    let (c, cookie) = core();
    let dest = c.home().join("in").join("f.bin");
    fs::create_dir_all(dest.parent().unwrap()).unwrap();
    let data = bytes(0, 1000);
    let r = finish(&c, &cookie, &file_finish(ID, &dest, &data, "fail"));
    assert_error(&r, 409, "PART_MISMATCH");
    write_part(&c, &cookie, ID, &dest, &data[..999]);
    let r = finish(&c, &cookie, &file_finish(ID, &dest, &data, "fail"));
    assert_error(&r, 409, "PART_MISMATCH");
    assert!(fs::read(part_of(ID, &dest)).unwrap() == data[..999]);
    assert!(!dest.exists());
}

#[test]
fn a_finish_sent_again_answers_the_same() {
    let (c, cookie) = core();
    let dir = c.home().join("in");
    fs::create_dir_all(&dir).unwrap();
    let dest = dir.join("x.txt");
    fs::write(&dest, b"old").unwrap();
    write_part(&c, &cookie, ID, &dest, b"new");
    let body = file_finish(ID, &dest, b"new", "keep");
    let first = finish(&c, &cookie, &body);
    assert_eq!(first.status, 200, "{}", first.body);
    let again = finish(&c, &cookie, &body);
    assert_eq!(again.status, 200, "{}", again.body);
    assert_eq!(again.json(), first.json());
    assert_eq!(names_in(&dir), vec!["x (1).txt", "x.txt"]);

    fs::write(dir.join("x (1).txt"), b"changed").unwrap();
    let again = finish(&c, &cookie, &body);
    assert_eq!(again.json(), first.json());
    assert_eq!(fs::read(dir.join("x (1).txt")).unwrap(), b"changed");
    assert_eq!(c.state().transfer_parts_kept(), 0);
}

#[test]
fn home_and_the_folders_above_hubs_are_merged_into() {
    let (c, cookie) = core();
    for (n, dest) in [c.home(), c.dir.path().to_path_buf()]
        .into_iter()
        .enumerate()
    {
        let id = format!("01JF0000000000000000000000-{}", 40 + n);
        let r = finish(&c, &cookie, &dir_finish(&id, &dest, "fail"));
        assert_eq!(r.status, 200, "{}", r.body);
        assert_eq!(r.json(), json!({"path": normalized(&c, &dest)}));
        assert_eq!(mtime_secs(&dest), (MTIME / 1000) as u64);
        assert_mode(&dest, 0o700);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&dest, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    assert!(c.data_dir().is_dir());
}

#[test]
fn a_folder_hub_keeps_is_not_merged_into() {
    let (c, cookie) = core();
    let dest = c.data_dir();
    let r = finish(&c, &cookie, &dir_finish(ID, &dest, "fail"));
    assert_error(&r, 403, "PATH_LOCKED");
    assert_ne!(mtime_secs(&dest), (MTIME / 1000) as u64);

    let dir = c.home().join("proj");
    fs::create_dir_all(&dir).unwrap();
    if !can_make_links(&dir) {
        return;
    }
    let link = dir.join("hubdata");
    hub_platform::make_link(&dest.to_string_lossy(), &link).unwrap();
    let r = finish(
        &c,
        &cookie,
        &dir_finish("01JF0000000000000000000000-18", &link, "fail"),
    );
    assert_error(&r, 403, "PATH_LOCKED");
    assert_ne!(mtime_secs(&dest), (MTIME / 1000) as u64);
}

fn dir_finish(id: &str, dest: &Path, conflict: &str) -> Value {
    json!({
        "id": id, "dest": dest.to_string_lossy(), "kind": "dir", "mtime": MTIME,
        "mode": 448, "conflict": conflict,
    })
}

#[cfg(unix)]
fn assert_mode(path: &Path, want: u32) {
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(
        fs::metadata(path).unwrap().permissions().mode() & 0o7777,
        want
    );
}

#[cfg(windows)]
fn assert_mode(_: &Path, _: u32) {}

#[test]
fn a_folder_is_made_or_merged_with_its_time() {
    let (c, cookie) = core();
    let dir = c.home().join("in");
    let empty = dir.join("empty");
    let r = finish(&c, &cookie, &dir_finish(ID, &empty, "fail"));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json(), json!({"path": normalized(&c, &empty)}));
    assert!(empty.is_dir());
    assert_eq!(mtime_secs(&empty), (MTIME / 1000) as u64);
    assert_mode(&empty, 0o700);
    assert_eq!(placed_row(&c, ID), None);

    let full = dir.join("full");
    fs::create_dir_all(&full).unwrap();
    fs::write(full.join("a.txt"), b"a").unwrap();
    let r = finish(
        &c,
        &cookie,
        &dir_finish("01JF0000000000000000000000-18", &full, "fail"),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(names_in(&full), vec!["a.txt"]);
    assert_eq!(mtime_secs(&full), (MTIME / 1000) as u64);
}

#[test]
fn a_folder_meeting_a_file_goes_as_asked() {
    let (c, cookie) = core();
    let dir = c.home().join("in");
    fs::create_dir_all(&dir).unwrap();
    let dest = dir.join("d");
    fs::write(&dest, b"file").unwrap();

    let r = finish(&c, &cookie, &dir_finish(ID, &dest, "fail"));
    assert_error(&r, 409, "SKIPPED_NEW_CONFLICT");
    assert!(dest.is_file());

    let r = finish(&c, &cookie, &dir_finish(ID, &dest, "keep"));
    assert_eq!(r.status, 200, "{}", r.body);
    let kept = dir.join("d (1)");
    assert_eq!(r.json(), json!({"path": normalized(&c, &kept)}));
    assert!(kept.is_dir());
    assert!(dest.is_file());
    let again = finish(&c, &cookie, &dir_finish(ID, &dest, "keep"));
    assert_eq!(again.json(), r.json());
    assert_eq!(names_in(&dir), vec!["d", "d (1)"]);

    let mut after = dir_finish(ID, &dest, "keep");
    after["mtime"] = json!(MTIME + 3_600_000);
    after["mode"] = json!(0o750);
    let r2 = finish(&c, &cookie, &after);
    assert_eq!(r2.status, 200, "{}", r2.body);
    assert_eq!(r2.json(), r.json());
    assert_eq!(mtime_secs(&kept), (MTIME / 1000 + 3600) as u64);
    assert_mode(&kept, 0o750);
    assert_eq!(names_in(&dir), vec!["d", "d (1)"]);

    fs::remove_dir(&kept).unwrap();
    fs::write(&kept, b"now a file").unwrap();
    let r3 = finish(&c, &cookie, &after);
    assert_eq!(r3.status, 200, "{}", r3.body);
    assert_eq!(r3.json(), r.json());
    assert_eq!(fs::read(&kept).unwrap(), b"now a file");
    fs::remove_file(&kept).unwrap();
    fs::create_dir(&kept).unwrap();

    let id = "01JF0000000000000000000000-18";
    let r = finish(&c, &cookie, &dir_finish(id, &dest, "replace"));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json(), json!({"path": normalized(&c, &dest)}));
    assert!(dest.is_dir());
    let items = trash_items(&c, &cookie);
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(items[0]["reason"], "replaced");
}

/// Windows: only with Developer Mode or as an administrator.
fn can_make_links(dir: &Path) -> bool {
    let probe = dir.join(".probe-link");
    let made = hub_platform::make_link("x", &probe).is_ok();
    let _ = fs::remove_file(&probe);
    made
}

fn link_finish(id: &str, dest: &Path, conflict: &str) -> Value {
    json!({
        "id": id, "dest": dest.to_string_lossy(), "kind": "link",
        "target": "/nonexistent/x", "conflict": conflict,
    })
}

#[test]
fn a_link_is_made_holding_its_target() {
    let (c, cookie) = core();
    let dir = c.home().join("in");
    fs::create_dir_all(&dir).unwrap();
    let dest = dir.join("l");
    let r = finish(&c, &cookie, &link_finish(ID, &dest, "fail"));
    if !can_make_links(&dir) {
        assert_error(&r, 409, "LINK_UNSUPPORTED");
        assert_eq!(
            r.json()["error"]["message"],
            "link not copied (points to /nonexistent/x)"
        );
        assert_eq!(names_in(&dir), Vec::<String>::new());
        return;
    }
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json(), json!({"path": normalized(&c, &dest)}));
    let target = fs::read_link(&dest).unwrap();
    assert_eq!(
        target.to_string_lossy().replace('\\', "/"),
        "/nonexistent/x"
    );
    assert_eq!(
        placed_row(&c, ID),
        Some((normalized(&c, &dest), String::new()))
    );

    let id = "01JF0000000000000000000000-18";
    let r = finish(&c, &cookie, &link_finish(id, &dest, "keep"));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(
        r.json(),
        json!({"path": normalized(&c, &dir.join("l (1)"))})
    );
    assert_eq!(names_in(&dir), vec!["l", "l (1)"]);
}

#[test]
fn finishing_takes_a_signed_in_browser() {
    let (c, _) = core();
    let dest = c.home().join("in");
    let body = dir_finish(ID, &dest, "fail").to_string();
    let cookie = sign_in(&c);
    assert_browser_only(&c, &cookie, "POST", FINISH, body.as_bytes());
    assert!(dest.is_dir());
}

const FILE: &str = "/api/files/transfer/file";
const DISCARD: &str = "/api/files/transfer/discard";

fn file_url(id: &str, dest: &Path, data: &[u8], conflict: &str) -> String {
    format!(
        "{FILE}?id={}&dest={}&size={}&sha256={}&mtime={MTIME}&mode=420&conflict={conflict}",
        encode(id),
        encode(&dest.to_string_lossy()),
        data.len(),
        sha256(data),
    )
}

fn part_files(dir: &Path) -> Vec<String> {
    names_in(dir)
        .into_iter()
        .filter(|n| n.contains(".alweice-part-"))
        .collect()
}

#[test]
fn a_small_file_is_put_at_its_name_in_one_request() {
    let (c, cookie) = core();
    let dir = c.home().join("in");
    let dest = dir.join("s.txt");
    let r = put(
        &c,
        &cookie,
        &file_url(ID, &dest, b"hello world", "fail"),
        b"hello world",
    );
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json(), json!({"path": normalized(&c, &dest)}));
    assert_eq!(fs::read(&dest).unwrap(), b"hello world");
    assert_eq!(mtime_secs(&dest), (MTIME / 1000) as u64);
    assert_mode(&dest, 0o644);
    assert_eq!(
        placed_row(&c, ID),
        Some((normalized(&c, &dest), sha256(b"hello world")))
    );

    let r = put(
        &c,
        &cookie,
        &file_url(ID, &dest, b"other text", "fail"),
        b"other text",
    );
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json(), json!({"path": normalized(&c, &dest)}));
    assert_eq!(fs::read(&dest).unwrap(), b"hello world");
    assert_eq!(part_files(&dir), Vec::<String>::new());
    assert_eq!(c.state().transfer_parts_kept(), 0);
}

#[test]
fn a_small_file_that_is_not_what_was_sent_leaves_nothing() {
    let (c, cookie) = core();
    let dir = c.home().join("in");
    fs::create_dir_all(&dir).unwrap();
    let dest = dir.join("s.txt");
    let mut url = file_url(ID, &dest, b"hello world", "fail");
    let r = put(&c, &cookie, &url, b"hello wurld");
    assert_error(&r, 409, "HASH_MISMATCH");
    url = file_url(ID, &dest, b"hello world!", "fail");
    let r = put(&c, &cookie, &url, b"hello world");
    assert_error(&r, 409, "HASH_MISMATCH");
    let r = put(
        &c,
        &cookie,
        &file_url(ID, &dest, b"hi", "fail"),
        b"hi there",
    );
    assert_error(&r, 409, "HASH_MISMATCH");
    assert_eq!(names_in(&dir), Vec::<String>::new());
    assert_eq!(placed_row(&c, ID), None);
}

#[test]
fn a_small_file_over_8_mib_is_refused() {
    let (c, cookie) = core();
    let dest = c.home().join("in").join("s.bin");
    let url = format!(
        "{FILE}?id={ID}&dest={}&size={}&sha256={}&mtime={MTIME}&conflict=fail",
        encode(&dest.to_string_lossy()),
        8 * 1024 * 1024 + 1,
        sha256(b""),
    );
    assert_error(&put(&c, &cookie, &url, b"abc"), 400, "BAD_REQUEST");
    assert!(!dest.parent().unwrap().exists());
}

fn discard(c: &TestCore, cookie: &str, parts: Value) -> Resp {
    post(c, cookie, DISCARD, &json!({ "parts": parts }))
}

#[test]
fn discarding_drops_the_parts_and_what_was_noted() {
    let (c, cookie) = core();
    let dir = c.home().join("in");
    let kept = dir.join("a.bin");
    let gone = dir.join("b.bin");
    write_part(&c, &cookie, ID, &kept, b"abc");
    let placed_id = "01JF0000000000000000000000-20";
    let small = dir.join("s.txt");
    let r = put(
        &c,
        &cookie,
        &file_url(placed_id, &small, b"s", "fail"),
        b"s",
    );
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(placed_row(&c, placed_id).is_some());

    let r = discard(
        &c,
        &cookie,
        json!([
            {"id": ID, "dest": kept.to_string_lossy()},
            {"id": "01JF0000000000000000000000-19", "dest": gone.to_string_lossy()},
            {"id": placed_id, "dest": small.to_string_lossy()},
        ]),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json(), json!({}));
    assert!(!part_of(ID, &kept).exists());
    assert_eq!(placed_row(&c, placed_id), None);
    assert_eq!(fs::read(&small).unwrap(), b"s");
}

#[test]
fn discarding_stops_a_writer() {
    let (c, cookie) = core();
    let dest = c.home().join("in").join("f.bin");
    let part = part_of(ID, &dest);
    let mut stuck = partial(
        &c,
        &cookie,
        &part_url(ID, &dest, "offset=0"),
        1_000_000,
        &bytes(0, 5000),
    );
    eventually(Duration::from_secs(10), "the writer wrote", || {
        fs::metadata(&part).is_ok_and(|m| m.len() == 5000)
    });
    let start = Instant::now();
    let r = discard(
        &c,
        &cookie,
        json!([{"id": ID, "dest": dest.to_string_lossy()}]),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "{:?}",
        start.elapsed()
    );
    assert!(!part.exists());
    stuck
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    read_all(&mut stuck);
}

#[test]
fn small_files_and_discards_take_a_signed_in_browser() {
    let (c, _) = core();
    let dest = c.home().join("in").join("s.txt");
    let cookie = sign_in(&c);
    assert_browser_only(
        &c,
        &cookie,
        "PUT",
        &file_url(ID, &dest, b"abc", "fail"),
        b"abc",
    );
    assert_eq!(fs::read(&dest).unwrap(), b"abc");

    let part_dest = c.home().join("in").join("f.bin");
    let id = "01JF0000000000000000000000-30";
    fs::write(part_of(id, &part_dest), b"x").unwrap();
    let body = json!({"parts": [{"id": id, "dest": part_dest.to_string_lossy()}]}).to_string();
    let cookie = sign_in(&c);
    assert_browser_only(&c, &cookie, "POST", DISCARD, body.as_bytes());
    assert!(!part_of(id, &part_dest).exists());
}
