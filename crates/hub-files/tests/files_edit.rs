#![cfg(feature = "testing")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::{JSON, Resp, TestCore, sign_in};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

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

fn file(c: &TestCore, name: &str, bytes: &[u8]) -> PathBuf {
    let dir = c.home().join("work");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    fs::write(&path, bytes).unwrap();
    path
}

/// Twice: enough of it that the encoding is guessed right.
const BIG5_TEXT: &str = "這是一個測試檔案，內容是中文。\n這是一個測試檔案，內容是中文。\n";

fn big5() -> Vec<u8> {
    let text = BIG5_TEXT.replace('\n', "\r\n");
    let (bytes, _, lost) = encoding_rs::BIG5.encode(&text);
    assert!(!lost);
    bytes.into_owned()
}

/// `false` where Windows does not let this user make one.
fn link(target: &Path, at: &Path) -> bool {
    match hub_platform::make_link(&target.to_string_lossy(), at) {
        Ok(()) => true,
        Err(e) if e.kind() == std::io::ErrorKind::Unsupported => false,
        Err(e) => panic!("{e}"),
    }
}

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

fn check(text: &str) -> Value {
    let sum = text.encode_utf16().fold(2_166_136_261u32, |h, unit| {
        (h ^ u32::from(unit)).wrapping_mul(16_777_619)
    });
    json!({"length": text.encode_utf16().count(), "sum": sum})
}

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

fn with(mut body: Value, more: Value) -> Value {
    for (key, value) in more.as_object().unwrap() {
        body[key] = value.clone();
    }
    body
}

fn save(c: &TestCore, cookie: &str, body: &Value) -> Resp {
    put(c, cookie, EDIT, body.to_string().as_bytes())
}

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
    for body in [&b"not json"[..], b"\xff", br#"{"path":"\ud83d"}"#] {
        assert_error(&put(&c, &cookie, EDIT, body), 400, "BAD_REQUEST");
    }
    assert_eq!(fs::read(&path).unwrap(), b"text");
    let relative = with(good, json!({"path": "work/a.txt"}));
    assert_error(&save(&c, &cookie, &relative), 400, "DIR_NOT_ABSOLUTE");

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
