#![cfg(feature = "testing")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::machines::browser;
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

fn part_of(id: &str, dest: &Path) -> PathBuf {
    let name = dest.file_name().unwrap().to_string_lossy();
    dest.parent()
        .unwrap()
        .join(format!(".{name}.alweice-part-{id}"))
}

fn bytes(from: usize, len: usize) -> Vec<u8> {
    (from..from + len).map(|i| (i % 251) as u8).collect()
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

/// Windows: only with Developer Mode or as an administrator.
fn can_make_links(dir: &Path) -> bool {
    let probe = dir.join(".probe-link");
    let made = hub_platform::make_link("x", &probe).is_ok();
    let _ = fs::remove_file(&probe);
    made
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
