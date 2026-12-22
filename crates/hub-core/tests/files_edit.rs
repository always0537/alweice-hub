//! Editing a text file (PRD-40) over real HTTP: reading one to edit and saving it (`GET` and `PUT
//! /api/files/edit`), and the same on another machine through the forward.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::machines::{connect_route, route_to};
use common::remote::{Answer, fake_remote, ok_remote};
use common::{JSON, Resp, TestCore, sign_in};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const MIB: u64 = 1024 * 1024;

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

fn edit_url(path: &Path, more: &str) -> String {
    format!(
        "/api/files/edit?path={}{more}",
        encode(&path.to_string_lossy())
    )
}

fn read(c: &TestCore, cookie: &str, path: &Path, more: &str) -> Resp {
    c.req("GET", &edit_url(path, more), &[("Cookie", cookie)], None)
}

fn read_ok(c: &TestCore, cookie: &str, path: &Path, more: &str) -> Value {
    let r = read(c, cookie, path, more);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()
}

/// `path` as the core spells it.
fn normalized(c: &TestCore, path: &Path) -> String {
    hub_platform::normalize_dir(&path.to_string_lossy(), &c.home())
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

fn hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn mtime_of(path: &Path) -> i64 {
    let modified = fs::metadata(path).unwrap().modified().unwrap();
    let since = modified.duration_since(std::time::UNIX_EPOCH).unwrap();
    i64::try_from(since.as_millis()).unwrap()
}

/// `home/work/<name>` with `bytes`, in a folder of its own.
fn file(c: &TestCore, name: &str, bytes: &[u8]) -> PathBuf {
    let dir = c.home().join("work");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    fs::write(&path, bytes).unwrap();
    path
}

/// A line in Big5 with CRLF, twice: enough of it that the encoding is guessed right.
const BIG5_TEXT: &str = "這是一個測試檔案，內容是中文。\n這是一個測試檔案，內容是中文。\n";

fn big5() -> Vec<u8> {
    let text = BIG5_TEXT.replace('\n', "\r\n");
    let (bytes, _, lost) = encoding_rs::BIG5.encode(&text);
    assert!(!lost);
    bytes.into_owned()
}

/// A link at `at` to `target`; `false` where Windows does not let this user make one.
fn link(target: &Path, at: &Path) -> bool {
    match hub_platform::make_link(&target.to_string_lossy(), at) {
        Ok(()) => true,
        Err(e) if e.kind() == std::io::ErrorKind::Unsupported => false,
        Err(e) => panic!("{e}"),
    }
}

#[cfg(unix)]
fn is_root(c: &TestCore) -> bool {
    use std::os::unix::fs::MetadataExt;
    fs::metadata(c.home()).unwrap().uid() == 0
}

fn set_read_only(path: &Path, read_only: bool) {
    let mut permissions = fs::metadata(path).unwrap().permissions();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        permissions.set_mode(if read_only { 0o444 } else { 0o644 });
    }
    #[cfg(windows)]
    permissions.set_readonly(read_only);
    fs::set_permissions(path, permissions).unwrap();
}

#[test]
fn a_file_is_read_to_edit() {
    let (c, cookie) = core();
    let big5 = big5();
    let utf16: Vec<u8> = "\u{feff}a中\r\nb\n"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let cases: [(&str, &[u8], Value); 4] = [
        (
            "utf8.txt",
            "a\n中\n".as_bytes(),
            json!({"encoding": "utf-8", "bom": false, "eol": "lf", "text": "a\n中\n"}),
        ),
        (
            "big5.txt",
            &big5,
            json!({"encoding": "big5", "bom": false, "eol": "crlf", "text": BIG5_TEXT}),
        ),
        (
            "utf16.txt",
            &utf16,
            json!({"encoding": "utf-16le", "bom": true, "eol": "lf", "text": "a中\nb\n"}),
        ),
        (
            "empty.txt",
            b"",
            json!({"encoding": "utf-8", "bom": false, "eol": "lf", "text": ""}),
        ),
    ];
    for (name, bytes, mut want) in cases {
        let path = file(&c, name, bytes);
        // Another spelling of the path: the answer has the core's own.
        let asked = c.home().join("work").join("..").join("work").join(name);
        let r = read(&c, &cookie, &asked, "");
        assert_eq!(r.status, 200, "{name}: {}", r.body);
        assert_eq!(r.all("cache-control"), ["no-store"], "{name}");
        want["path"] = json!(normalized(&c, &path));
        want["hash"] = json!(hash(bytes));
        want["size"] = json!(bytes.len());
        want["mtime"] = json!(mtime_of(&path));
        want["readable"] = json!(true);
        want["writable"] = json!(true);
        want["lock"] = json!(null);
        assert_eq!(r.json(), want, "{name}");
    }
}

#[test]
fn known_content_is_not_sent_again() {
    let (c, cookie) = core();
    let path = file(&c, "a.txt", b"text\n");
    let known = hash(b"text\n");
    let body = read_ok(&c, &cookie, &path, &format!("&known={known}"));
    assert_eq!(
        body,
        json!({
            "same": true,
            "hash": known,
            "size": 5,
            "mtime": mtime_of(&path),
            "writable": true,
            "lock": null,
        })
    );
    let other = hash(b"other");
    let body = read_ok(&c, &cookie, &path, &format!("&known={other}"));
    assert_eq!(body["text"], "text\n");
    assert_eq!(body.get("same"), None);
}

#[test]
fn an_encoding_can_be_asked_for() {
    let (c, cookie) = core();
    let path = file(&c, "a.txt", &big5());
    let body = read_ok(&c, &cookie, &path, "&encoding=big5");
    assert_eq!(
        (&body["readable"], &body["text"]),
        (&json!(true), &json!(BIG5_TEXT))
    );
    let body = read_ok(&c, &cookie, &path, "&encoding=utf-8");
    assert_eq!(
        (&body["readable"], &body["encoding"]),
        (&json!(false), &json!("utf-8"))
    );
    let r = read(&c, &cookie, &path, "&encoding=klingon");
    assert_error(&r, 400, "BAD_REQUEST");
}

#[test]
fn the_size_that_can_be_edited() {
    let (c, cookie) = core();
    let limit = usize::try_from(10 * MIB).unwrap();
    let path = file(&c, "a.txt", &vec![b'a'; limit]);
    let body = read_ok(&c, &cookie, &path, "");
    assert_eq!(body["size"], json!(limit));

    fs::write(&path, vec![b'a'; limit + 1]).unwrap();
    assert_error(&read(&c, &cookie, &path, ""), 400, "TOO_BIG");
    let body = read_ok(&c, &cookie, &path, "&editing=1");
    assert_eq!(body["text"].as_str().unwrap().len(), limit + 1);

    let sparse = fs::File::create(&path).unwrap();
    sparse.set_len(64 * MIB + 1).unwrap();
    assert_error(&read(&c, &cookie, &path, "&editing=1"), 400, "TOO_BIG");
}

#[test]
fn what_cannot_be_read_to_edit() {
    let (c, cookie) = core();
    let missing = c.home().join("missing.txt");
    assert_error(&read(&c, &cookie, &missing, ""), 404, "FILE_NOT_FOUND");
    assert_error(&read(&c, &cookie, &c.home(), ""), 400, "NOT_A_FILE");
    let relative = Path::new("work/a.txt");
    assert_error(&read(&c, &cookie, relative, ""), 400, "DIR_NOT_ABSOLUTE");
    let binary = file(&c, "a.bin", b"a\0b");
    assert_error(&read(&c, &cookie, &binary, ""), 400, "NOT_TEXT");
    // The NULs of UTF-16 with its mark are text.
    let utf16 = file(&c, "a.txt", b"\xff\xfea\0b\0");
    assert_eq!(read_ok(&c, &cookie, &utf16, "")["text"], "ab");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if !is_root(&c) {
            let closed = file(&c, "closed.txt", b"text");
            fs::set_permissions(&closed, fs::Permissions::from_mode(0o200)).unwrap();
            assert_error(&read(&c, &cookie, &closed, ""), 400, "FILE_UNREADABLE");
        }
        let fifo = c.home().join("fifo");
        let made = std::process::Command::new("mkfifo").arg(&fifo).status();
        assert!(made.unwrap().success());
        let start = std::time::Instant::now();
        assert_error(&read(&c, &cookie, &fifo, ""), 400, "NOT_A_FILE");
        assert!(start.elapsed() < std::time::Duration::from_secs(3));
    }
}

#[test]
fn whether_it_can_be_written() {
    let (c, cookie) = core();
    let path = file(&c, "a.txt", b"text");
    let before = mtime_of(&path);
    assert_eq!(read_ok(&c, &cookie, &path, "")["writable"], true);
    assert_eq!(mtime_of(&path), before);
    assert_eq!(fs::read(&path).unwrap(), b"text");

    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;
        let held = fs::File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(&path)
            .unwrap();
        assert!(fs::File::options().write(true).open(&path).is_err());
        assert_eq!(read_ok(&c, &cookie, &path, "")["writable"], true);
        drop(held);
    }
    #[cfg(unix)]
    if is_root(&c) {
        return;
    }
    set_read_only(&path, true);
    let body = read_ok(&c, &cookie, &path, "");
    set_read_only(&path, false);
    assert_eq!(body["writable"], false);
}

/// A trash folder of this core's (as one on another drive is) with a file in it; the file.
fn trashed_file(c: &TestCore) -> PathBuf {
    let root = c.home().join(".alweice-trash-x");
    fs::create_dir(&root).unwrap();
    c.db()
        .execute(
            "INSERT INTO trash_roots (root) VALUES (?1)",
            [root.to_string_lossy()],
        )
        .unwrap();
    let path = root.join("deleted.txt");
    fs::write(&path, b"trashed").unwrap();
    path
}

#[test]
fn what_hub_keeps_is_said_so() {
    let (c, cookie) = core();
    let plain = file(&c, "a.txt", b"text");
    assert_eq!(read_ok(&c, &cookie, &plain, "")["lock"], json!(null));
    let kept = c.data_dir().join("notes.txt");
    fs::write(&kept, b"kept").unwrap();
    assert_eq!(read_ok(&c, &cookie, &kept, "")["lock"], "hub");
    let trashed = trashed_file(&c);
    assert_eq!(read_ok(&c, &cookie, &trashed, "")["lock"], "trash");
    let to_kept = c.home().join("work").join("link.txt");
    if link(&kept, &to_kept) {
        let body = read_ok(&c, &cookie, &to_kept, "");
        assert_eq!(body["lock"], "hub");
        // The path is the one that was opened.
        assert_eq!(body["path"], json!(normalized(&c, &to_kept)));
    }
}

#[test]
fn editing_takes_a_signed_in_browser() {
    let (c, cookie) = core();
    let path = file(&c, "a.txt", b"text");
    let url = edit_url(&path, "");
    assert_eq!(c.req("GET", &url, &[], None).status, 401);
    let r = c.req("GET", &url, &[("Authorization", &c.bearer())], None);
    assert_error(&r, 403, "BROWSER_ONLY");
    let r = c.req("POST", "/api/lock", &[("Cookie", &cookie), JSON], None);
    assert_eq!(r.status, 204, "{}", r.body);
    assert_error(&read(&c, &cookie, &path, ""), 423, "LOCKED");
}

/// Saves `body` with the header line `auth`, sent as the web app does.
fn put_as(c: &TestCore, auth: &str, url: &str, body: &[u8]) -> Resp {
    let head = format!(
        "PUT {url} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\n\
         X-Alweice-Upload: 1\r\nContent-Type: application/octet-stream\r\nConnection: close\r\n\
         {auth}\r\nContent-Length: {}\r\n\r\n",
        body.len(),
        port = c.port
    );
    common::raw(c.port, &[head.as_bytes(), body].concat())
}

fn put(c: &TestCore, cookie: &str, url: &str, body: &[u8]) -> Resp {
    put_as(c, &format!("Cookie: {cookie}"), url, body)
}

const EDIT: &str = "/api/files/edit";
const REMOTE_EDIT: &str = "/api/machines/m1/api/files/edit";

#[test]
fn a_save_is_streamed_to_a_remote() {
    let (a, cookie) = core();
    let remote = ok_remote(&a);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    let body = vec![b'x'; 200 * 1024];
    let r = put(&a, &cookie, REMOTE_EDIT, &body);
    assert_eq!(r.status, 200, "{}", r.body);
    let seen = remote.seen_at(EDIT);
    assert_eq!(seen.len(), 1, "{seen:?}");
    let seen = &seen[0];
    assert_eq!(seen.method, "PUT");
    assert!(seen.body.as_bytes() == body.as_slice());
    assert_eq!(seen.header("content-length"), Some("204800"));
    assert_eq!(seen.header("transfer-encoding"), None);
    assert_eq!(seen.header("x-alweice-via"), Some("browser"));
    assert_eq!(seen.header("x-alweice-upload"), Some("1"));
    assert_eq!(seen.header("cookie"), None);
    assert_eq!(seen.header("origin"), None);
}

#[test]
fn a_refused_save_is_not_sent_again() {
    let (a, cookie) = core();
    let remote = fake_remote(
        &a,
        Arc::new(|seen, _| {
            if seen.path == EDIT {
                Answer::json(
                    401,
                    r#"{"error":{"code":"UNAUTHORIZED","message":"Sign in first."}}"#,
                )
            } else {
                Answer::json(200, "{}")
            }
        }),
    );
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    a.machines()
        .set_token_for_test(&"m1".to_string(), "new-token");
    let r = put(&a, &cookie, REMOTE_EDIT, b"{}");
    assert_error(&r, 502, "MACHINE_UNREACHABLE");
    assert_eq!(remote.seen_at(EDIT).len(), 1);
}

#[test]
fn this_cores_token_never_saves_on_a_remote() {
    let (a, _) = core();
    let remote = ok_remote(&a);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    let bearer = format!("Authorization: {}", a.bearer());
    for auth in [
        bearer.clone(),
        format!("{bearer}\r\nX-Alweice-Via: browser"),
    ] {
        let r = put_as(&a, &auth, REMOTE_EDIT, b"{}");
        assert_error(&r, 403, "BROWSER_ONLY");
    }
    assert!(remote.seen_at(EDIT).is_empty());
}
