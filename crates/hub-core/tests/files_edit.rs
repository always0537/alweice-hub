//! Editing a text file (PRD-40) over real HTTP: reading one to edit and saving it (`GET` and `PUT
//! /api/files/edit`), and the same on another machine through the forward.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::machines::{connect_route, connect_to, route_to};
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
    let save = edits(&path, b"text", "text", &[(0, 4, "gone")]).to_string();
    let put_with = |auth: &str| put_as(&c, auth, EDIT, save.as_bytes());
    assert_eq!(put_with("X-Nothing: 1").status, 401);
    let bearer = format!("Authorization: {}", c.bearer());
    assert_error(&put_with(&bearer), 403, "BROWSER_ONLY");
    let r = c.req("POST", "/api/lock", &[("Cookie", &cookie), JSON], None);
    assert_eq!(r.status, 204, "{}", r.body);
    assert_error(&read(&c, &cookie, &path, ""), 423, "LOCKED");
    let r = put_with(&format!("Cookie: {cookie}"));
    assert_error(&r, 423, "LOCKED");
    assert_eq!(fs::read(&path).unwrap(), b"text");
}

/// Sends `body` to `url` as the web app does, with the header line `auth`.
fn put_at(port: u16, auth: &str, url: &str, body: &[u8]) -> Resp {
    let head = format!(
        "PUT {url} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\n\
         X-Alweice-Upload: 1\r\nContent-Type: application/octet-stream\r\nConnection: close\r\n\
         {auth}\r\nContent-Length: {}\r\n\r\n",
        body.len(),
    );
    common::raw(port, &[head.as_bytes(), body].concat())
}

fn put_as(c: &TestCore, auth: &str, url: &str, body: &[u8]) -> Resp {
    put_at(c.port, auth, url, body)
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
    assert_error(&r, 424, "MACHINE_UNREACHABLE");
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

/// Length and 32-bit FNV-1a of `text` in UTF-16 units, as the web app counts them.
fn check(text: &str) -> Value {
    let sum = text.encode_utf16().fold(2_166_136_261u32, |h, unit| {
        (h ^ u32::from(unit)).wrapping_mul(16_777_619)
    });
    json!({"length": text.encode_utf16().count(), "sum": sum})
}

/// `text` with `changes`, all of them ASCII positions in order.
fn with_changes(text: &str, changes: &[(usize, usize, &str)]) -> String {
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut out = Vec::new();
    let mut at = 0;
    for (from, to, insert) in changes {
        out.extend_from_slice(&units[at..*from]);
        out.extend(insert.encode_utf16());
        at = *to;
    }
    out.extend_from_slice(&units[at..]);
    String::from_utf16(&out).unwrap()
}

/// The save the web app sends for `changes` to a UTF-8 file with LF that holds `bytes`, which
/// read as `text`.
fn edits(path: &Path, bytes: &[u8], text: &str, changes: &[(usize, usize, &str)]) -> Value {
    let listed: Vec<Value> = changes
        .iter()
        .map(|(from, to, insert)| json!({"from": from, "to": to, "insert": insert}))
        .collect();
    json!({
        "path": path.to_string_lossy(),
        "base": hash(bytes),
        "encoding": "utf-8",
        "eol": "lf",
        "changes": listed,
        "check": check(&with_changes(text, changes)),
    })
}

/// The save that makes a file that is gone again, with `text`.
fn new_file(path: &Path, text: &str) -> Value {
    json!({
        "path": path.to_string_lossy(),
        "base": null,
        "encoding": "utf-8",
        "bom": false,
        "eol": "lf",
        "changes": [{"from": 0, "to": 0, "insert": text}],
        "check": check(text),
    })
}

/// `body` with the keys of `more` set.
fn with(mut body: Value, more: Value) -> Value {
    for (key, value) in more.as_object().unwrap() {
        body[key] = value.clone();
    }
    body
}

fn save(c: &TestCore, cookie: &str, body: &Value) -> Resp {
    put(c, cookie, EDIT, body.to_string().as_bytes())
}

/// The answer is `200` with what is on the disk at `path`, which is `want`.
fn assert_saved(r: &Resp, path: &Path, want: &[u8]) {
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(fs::read(path).unwrap(), want);
    assert_eq!(
        r.json(),
        json!({"hash": hash(want), "size": want.len(), "mtime": mtime_of(path)})
    );
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// Nothing else was left in the folder of `path`.
fn assert_alone(path: &Path) {
    let name = path.file_name().unwrap().to_str().unwrap();
    assert_eq!(names_in(path.parent().unwrap()), [name]);
}

#[test]
fn a_save_changes_only_what_was_edited() {
    let (c, cookie) = core();
    let old = big5();
    let path = file(&c, "a.txt", &old);
    let body = with(
        edits(&path, &old, BIG5_TEXT, &[(0, 1, "那")]),
        json!({"encoding": "big5", "eol": "crlf"}),
    );
    let r = save(&c, &cookie, &body);
    let (first, _, _) = encoding_rs::BIG5.encode("那");
    let want = [&first, &old[2..]].concat();
    assert_saved(&r, &path, &want);
    assert_eq!(r.all("cache-control"), ["no-store"]);
    assert_alone(&path);

    let body = read_ok(&c, &cookie, &path, "");
    assert_eq!(body["text"], with_changes(BIG5_TEXT, &[(0, 1, "那")]));
}

#[test]
fn a_file_changed_since_is_not_written() {
    let (c, cookie) = core();
    let path = file(&c, "a.txt", b"mine");
    let body = edits(&path, b"mine", "mine", &[(0, 0, "x")]);
    fs::write(&path, b"theirs").unwrap();
    assert_error(&save(&c, &cookie, &body), 409, "CHANGED");
    let body = new_file(&path, "mine");
    assert_error(&save(&c, &cookie, &body), 409, "CHANGED");
    assert_eq!(fs::read(&path).unwrap(), b"theirs");

    let body = edits(&path, b"theirs", "theirs", &[(0, 0, "x")]);
    assert_saved(&save(&c, &cookie, &body), &path, b"xtheirs");
    assert_error(&save(&c, &cookie, &body), 409, "CHANGED");
    assert_eq!(fs::read(&path).unwrap(), b"xtheirs");
    assert_alone(&path);
}

#[test]
fn a_result_that_does_not_match_is_not_written() {
    let (c, cookie) = core();
    let path = file(&c, "a.txt", b"the old words");
    let good = edits(&path, b"the old words", "the old words", &[(4, 7, "new")]);
    let right = good["check"].clone();
    let whole = with(
        good.clone(),
        json!({"full": true, "changes": [{"from": 0, "to": 13, "insert": "the new words"}]}),
    );
    let log = || fs::read_to_string(c.data_dir().join("logs").join("core.log")).unwrap_or_default();
    let count = || log().matches("nothing was written").count();
    for body in [&good, &whole] {
        for wrong in [
            json!({"length": 12, "sum": right["sum"]}),
            json!({"length": 13, "sum": 1}),
        ] {
            let before = count();
            let r = save(&c, &cookie, &with(body.clone(), json!({"check": wrong})));
            assert_error(&r, 409, "CHECK_FAILED");
            assert_eq!(count(), before + 1);
        }
    }
    assert_eq!(fs::read(&path).unwrap(), b"the old words");
    assert_alone(&path);
    let log = log();
    assert!(log.contains("a.txt"), "{log}");
    assert!(!log.contains("words") && !log.contains("new"), "{log}");
}

#[test]
fn the_whole_text_can_be_sent() {
    let (c, cookie) = core();
    let old = b"\xef\xbb\xbfa\r\nb\r\n";
    let path = file(&c, "a.txt", old);
    let body = with(
        edits(&path, old, "a\nb\n", &[(0, 4, "c\n\u{4e2d}\n")]),
        json!({"full": true, "eol": "crlf"}),
    );
    let want = "\u{feff}c\r\n\u{4e2d}\r\n".as_bytes();
    assert_saved(&save(&c, &cookie, &body), &path, want);

    for changes in [&[][..], &[(0, 1, "x"), (1, 2, "y")]] {
        let text = "c\n\u{4e2d}\n";
        let body = with(edits(&path, want, text, changes), json!({"full": true}));
        assert_error(&save(&c, &cookie, &body), 400, "BAD_REQUEST");
    }
    assert_eq!(fs::read(&path).unwrap(), want);
}

#[test]
fn a_file_becomes_utf8() {
    let (c, cookie) = core();
    let old = big5();
    let text = with_changes(BIG5_TEXT, &[(0, 0, "😀")]);
    let in_utf8 = text.replace('\n', "\r\n");
    let path = file(&c, "a.txt", &old);
    let body = with(
        edits(&path, &old, BIG5_TEXT, &[(0, 0, "😀")]),
        json!({"encoding": "big5", "eol": "crlf", "convert": "utf-8"}),
    );
    let r = save(&c, &cookie, &with(body.clone(), json!({"convert": "big5"})));
    assert_error(&r, 400, "BAD_REQUEST");
    assert_eq!(fs::read(&path).unwrap(), old);
    assert_saved(&save(&c, &cookie, &body), &path, in_utf8.as_bytes());

    // The whole text, sent after a check that failed, is converted too.
    fs::write(&path, &old).unwrap();
    let whole = json!({"full": true, "changes": [{"from": 0, "to": 0, "insert": text}]});
    let r = save(&c, &cookie, &with(body, whole));
    assert_saved(&r, &path, in_utf8.as_bytes());
}

#[test]
fn a_deleted_file_is_saved_again() {
    let (c, cookie) = core();
    let path = c.home().join("work").join("deep").join("a.txt");
    let body = with(
        new_file(&path, "a\n中\n"),
        json!({"encoding": "utf-16le", "bom": true, "eol": "crlf"}),
    );
    for changes in [
        json!([]),
        json!([{"from": 0, "to": 1, "insert": "a"}]),
        json!([{"from": 0, "to": 0, "insert": "a"}, {"from": 0, "to": 0, "insert": "b"}]),
    ] {
        let r = save(
            &c,
            &cookie,
            &with(body.clone(), json!({"changes": changes})),
        );
        assert_error(&r, 400, "BAD_REQUEST");
    }
    assert!(!c.home().join("work").exists());
    let want: Vec<u8> = "\u{feff}a\r\n中\r\n"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    assert_saved(&save(&c, &cookie, &body), &path, &want);
    assert_alone(&path);

    let under_a_file = path.join("sub").join("b.txt");
    let r = save(&c, &cookie, &new_file(&under_a_file, "b"));
    assert_error(&r, 500, "FAILED");
    assert_eq!(fs::read(&path).unwrap(), want);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode();
        let plain = path.with_file_name("plain.txt");
        fs::write(&plain, b"x").unwrap();
        assert_eq!(mode(&path), mode(&plain));
    }

    let (at, gone) = (path.with_file_name("link.txt"), path.with_file_name("gone"));
    if link(&gone.join("c.txt"), &at) {
        let r = save(&c, &cookie, &new_file(&at, "c"));
        assert_saved(&r, &gone.join("c.txt"), b"c");
        assert!(fs::symlink_metadata(&at).unwrap().is_symlink());
    }
}

#[test]
fn a_missing_file_is_not_made_by_itself() {
    let (c, cookie) = core();
    let path = file(&c, "a.txt", b"text");
    let body = edits(&path, b"text", "text", &[(0, 0, "x")]);
    fs::remove_file(&path).unwrap();
    assert_error(&save(&c, &cookie, &body), 404, "ITEM_GONE");
    assert_eq!(names_in(path.parent().unwrap()), Vec::<String>::new());
}

#[test]
fn a_character_the_encoding_lacks() {
    let (c, cookie) = core();
    let old = big5();
    let path = file(&c, "a.txt", &old);
    let body = with(
        edits(&path, &old, BIG5_TEXT, &[(0, 0, "a😀")]),
        json!({"encoding": "big5", "eol": "crlf"}),
    );
    let r = save(&c, &cookie, &body);
    assert_error(&r, 400, "UNENCODABLE");
    let answer = r.json();
    assert_eq!(
        answer,
        json!({"error": {
            "code": "UNENCODABLE",
            "message": answer["error"]["message"],
            "detail": "😀",
        }})
    );
    assert_eq!(fs::read(&path).unwrap(), old);
    let r = save(&c, &cookie, &with(body, json!({"base": hash(b"other")})));
    assert_error(&r, 409, "CHANGED");
    assert_eq!(r.json()["error"].get("detail"), None);
}

#[test]
fn what_hub_keeps_is_never_written() {
    let (c, cookie) = core();
    let kept = c.data_dir().join("config.json");
    fs::write(&kept, b"{}").unwrap();
    let token = c.data_dir().join("token");
    fs::write(&token, b"secret").unwrap();
    let trashed = trashed_file(&c);
    let inside = |path: &Path| {
        let before = fs::read(path).unwrap();
        let text = String::from_utf8(before.clone()).unwrap();
        let mut paths = vec![path.to_path_buf()];
        let at = path.with_file_name("link");
        let at = c.home().join(at.file_name().unwrap());
        if link(path, &at) {
            paths.push(at.clone());
        }
        for asked in &paths {
            let r = save(&c, &cookie, &edits(asked, &before, &text, &[(0, 0, "x")]));
            assert_error(&r, 403, "PATH_LOCKED");
        }
        let _ = fs::remove_file(&at);
        assert_eq!(fs::read(path).unwrap(), before);
    };
    for path in [&kept, &token, &trashed] {
        inside(path);
    }

    let before = common::files_under(&c.data_dir()).len();
    let new = c.data_dir().join("new").join("a.txt");
    assert_error(&save(&c, &cookie, &new_file(&new, "x")), 403, "PATH_LOCKED");
    let in_trash = trashed.with_file_name("a.txt");
    let r = save(&c, &cookie, &new_file(&in_trash, "x"));
    assert_error(&r, 403, "PATH_LOCKED");
    assert!(!in_trash.exists());
    let at = c.home().join("dangling");
    if link(&new, &at) {
        assert_error(&save(&c, &cookie, &new_file(&at, "x")), 403, "PATH_LOCKED");
    }
    // Through a folder that is not there: nothing may be made on the way either.
    let at = c.home().join("roundabout");
    let data = c.data_dir();
    let back = Path::new("missing/..").join(data.file_name().unwrap());
    let target = data.parent().unwrap().join(back).join("b.txt");
    if link(&target, &at) {
        assert_error(&save(&c, &cookie, &new_file(&at, "x")), 403, "PATH_LOCKED");
    }
    assert!(!data.parent().unwrap().join("missing").exists());
    assert!(!data.join("new").exists());
    assert_eq!(common::files_under(&data).len(), before);
}

#[test]
fn a_file_that_cannot_be_written() {
    let (c, cookie) = core();
    let path = file(&c, "a.txt", b"text");
    let body = edits(&path, b"text", "text", &[(0, 0, "x")]);

    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;
        for share in [0, FILE_SHARE_READ] {
            let held = fs::File::options()
                .read(true)
                .share_mode(share)
                .open(&path)
                .unwrap();
            assert_error(&save(&c, &cookie, &body), 409, "IN_USE");
            drop(held);
            assert_eq!(fs::read(&path).unwrap(), b"text");
        }
    }
    #[cfg(unix)]
    if is_root(&c) {
        return;
    }
    set_read_only(&path, true);
    let r = save(&c, &cookie, &body);
    set_read_only(&path, false);
    assert_error(&r, 400, "PERMISSION_DENIED");
    assert_eq!(fs::read(&path).unwrap(), b"text");
    assert_alone(&path);
}

#[test]
fn a_link_stays_a_link() {
    let (c, cookie) = core();
    let path = file(&c, "a.txt", b"text");
    let at = c.home().join("link.txt");
    let target = Path::new("work").join("a.txt");
    if !link(&target, &at) {
        return;
    }
    let body = edits(&at, b"text", "text", &[(0, 4, "new")]);
    assert_saved(&save(&c, &cookie, &body), &path, b"new");
    assert_eq!(fs::read_link(&at).unwrap(), target);
    assert_alone(&path);
}

#[test]
fn a_bad_save() {
    let (c, cookie) = core();
    let path = file(&c, "a.txt", b"text");
    let good = edits(&path, b"text", "text", &[(0, 0, "x")]);
    let change = |from: i32, to: i32| json!({"from": from, "to": to, "insert": "y"});
    let mut bad = vec![
        with(good.clone(), json!({"changes": [change(4, 5)]})),
        with(good.clone(), json!({"changes": [change(-1, 0)]})),
        with(good.clone(), json!({"changes": [change(2, 1)]})),
        with(
            good.clone(),
            json!({"changes": [change(0, 3), change(2, 4)]}),
        ),
        with(
            good.clone(),
            json!({"changes": [change(3, 4), change(0, 1)]}),
        ),
        with(good.clone(), json!({"encoding": "klingon"})),
        with(good.clone(), json!({"encoding": "iso-2022-jp"})),
        with(good.clone(), json!({"eol": "cr"})),
        json!([]),
    ];
    for key in ["path", "base", "encoding", "eol", "changes", "check"] {
        let mut without = good.clone();
        without.as_object_mut().unwrap().remove(key);
        bad.push(without);
    }
    for body in &bad {
        let r = save(&c, &cookie, body);
        assert_eq!(
            (r.status, r.code().as_str()),
            (400, "BAD_REQUEST"),
            "{body}"
        );
    }
    for body in [
        &b"not json"[..],
        b"\xff",
        // Half a surrogate pair.
        br#"{"path":"\ud83d"}"#,
    ] {
        assert_error(&put(&c, &cookie, EDIT, body), 400, "BAD_REQUEST");
    }
    assert_eq!(fs::read(&path).unwrap(), b"text");
    let relative = with(good, json!({"path": "work/a.txt"}));
    assert_error(&save(&c, &cookie, &relative), 400, "DIR_NOT_ABSOLUTE");

    // Big5 taken as UTF-8: saving would lose what cannot be read.
    let old = big5();
    fs::write(&path, &old).unwrap();
    let shown = String::from_utf8_lossy(&old).replace("\r\n", "\n");
    let plain = edits(&path, &old, &shown, &[(0, 0, "x")]);
    for more in [
        json!({}),
        json!({"convert": "utf-8"}),
        json!({"full": true, "changes": [change(0, 0)], "check": check("y")}),
    ] {
        let r = save(&c, &cookie, &with(plain.clone(), more));
        assert_error(&r, 400, "BAD_REQUEST");
        assert_eq!(fs::read(&path).unwrap(), old);
    }
}

#[test]
fn the_size_of_a_save() {
    use std::io::{Read, Write};
    let (mut c, _) = core();
    c.upload_idle = Some(std::time::Duration::from_secs(1));
    c.restart();
    let cookie = sign_in(&c);
    let path = file(&c, "a.txt", b"text");
    let big = "b".repeat(1024 * 1024);
    let body = edits(&path, b"text", "text", &[(4, 4, &big)]);
    let want = format!("text{big}");
    assert_saved(&save(&c, &cookie, &body), &path, want.as_bytes());

    let over = vec![b' '; 64 * 1024 * 1024 + 1];
    assert_error(&put(&c, &cookie, EDIT, &over), 413, "PAYLOAD_TOO_LARGE");

    let mut s = std::net::TcpStream::connect(("127.0.0.1", c.port)).unwrap();
    s.set_read_timeout(Some(std::time::Duration::from_secs(20)))
        .unwrap();
    write!(
        s,
        "PUT {EDIT} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nCookie: {cookie}\r\nX-Alweice-Upload: 1\r\n\
         Content-Type: application/octet-stream\r\nContent-Length: 1000\r\n\
         Connection: close\r\n\r\n{{",
        c.port
    )
    .unwrap();
    let mut answer = Vec::new();
    let _ = s.read_to_end(&mut answer);
    let answer = String::from_utf8_lossy(&answer);
    assert!(answer.starts_with("HTTP/1.1 400"), "{answer}");
    assert!(answer.contains("\"FAILED\""), "{answer}");
    assert_eq!(fs::read(&path).unwrap(), want.as_bytes());
}

#[test]
fn two_saves_at_once_take_turns() {
    let (c, cookie) = core();
    // Big enough that the two overlap.
    let text = "line\n".repeat(400_000);
    let path = file(&c, "a.txt", text.as_bytes());
    let at = c.home().join("link.txt");
    let linked = link(&path, &at);
    let other = if linked { at } else { path.clone() };
    let mut old = text.into_bytes();
    for round in 0..3 {
        let shown = String::from_utf8(old.clone()).unwrap();
        let inserts = [format!("a{round}"), format!("b{round}")];
        let bodies = [&path, &other]
            .iter()
            .zip(&inserts)
            .map(|(p, insert)| edits(p, &old, &shown, &[(0, 0, insert)]).to_string())
            .collect::<Vec<_>>();
        let (port, cookie) = (c.port, &cookie);
        let answers: Vec<Resp> = std::thread::scope(|s| {
            let sent: Vec<_> = bodies
                .iter()
                .map(|b| {
                    s.spawn(move || put_at(port, &format!("Cookie: {cookie}"), EDIT, b.as_bytes()))
                })
                .collect();
            sent.into_iter().map(|t| t.join().unwrap()).collect()
        });
        let won = usize::from(answers[0].status != 200);
        assert_error(&answers[1 - won], 409, "CHANGED");
        old = [inserts[won].as_bytes(), &old].concat();
        assert_saved(&answers[won], &path, &old);
    }
    assert_alone(&path);
}

#[test]
fn a_browser_edits_another_cores_file() {
    let (a, cookie) = core();
    let b = TestCore::start(&[]);
    connect_to(&a, "m1", &b);
    let path = file(&b, "a.txt", b"text");
    let url = format!("/api/machines/m1{}", edit_url(&path, ""));
    let r = a.req("GET", &url, &[("Cookie", &cookie)], None);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["text"], "text");
    let body = edits(&path, b"text", "text", &[(4, 4, " more")]).to_string();
    let r = put(&a, &cookie, REMOTE_EDIT, body.as_bytes());
    assert_saved(&r, &path, b"text more");
    assert!(!a.home().join("work").exists());
}

#[test]
fn old_leftovers_of_the_same_file_go() {
    let (c, cookie) = core();
    let path = file(&c, "a.txt", b"text");
    let now = std::time::SystemTime::now();
    let left = |name: String, hours: u64| {
        let at = file(&c, &name, b"left");
        let then = now - std::time::Duration::from_secs(hours * 60 * 60);
        let opened = fs::File::options().write(true).open(at).unwrap();
        opened.set_modified(then).unwrap();
        name
    };
    let id = |n: u8| format!("{n:032x}");
    let old = left(format!(".a.txt.alweice-edit-{}", id(1)), 2);
    let mut want = vec![
        "a.txt".to_string(),
        left(format!(".a.txt.alweice-edit-{}", id(2)), 0),
        left(format!(".b.txt.alweice-edit-{}", id(3)), 2),
        left(format!("a.txt.alweice-backup-{}", id(4)), 24 * 365),
    ];
    want.sort();
    let body = edits(&path, b"text", "text", &[(0, 0, "x")]);
    assert_saved(&save(&c, &cookie, &body), &path, b"xtext");
    let names = names_in(path.parent().unwrap());
    assert!(!names.contains(&old), "{names:?}");
    assert_eq!(names, want);
}

#[test]
fn a_file_with_the_longest_name_is_saved() {
    let (c, cookie) = core();
    for name in ["a".repeat(255), "中".repeat(85)] {
        let path = file(&c, &name, b"text");
        let body = edits(&path, b"text", "text", &[(0, 0, "x")]);
        assert_saved(&save(&c, &cookie, &body), &path, b"xtext");
        // Written to in place, the file has its copy beside it for a while.
        let other = c.home().join("other");
        fs::hard_link(&path, &other).unwrap();
        let body = edits(&path, b"xtext", "xtext", &[(0, 1, "")]);
        assert_saved(&save(&c, &cookie, &body), &path, b"text");
        fs::remove_file(&other).unwrap();
        fs::remove_file(&path).unwrap();
        let r = save(&c, &cookie, &new_file(&path, "again"));
        assert_saved(&r, &path, b"again");
        assert_alone(&path);
        fs::remove_file(&path).unwrap();
    }
}
