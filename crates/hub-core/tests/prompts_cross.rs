#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::machines::browser;
use common::{Resp, TestCore, sign_in};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const PROMPTS: &str = "/api/agents/prompts";
const LIMIT: usize = 512 * 1024;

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

fn hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn add(c: &TestCore, cookie: &str, kind: &str, dir: Option<&Path>, name: &str) -> String {
    let body = json!({"kind": kind, "dir": dir.map(Path::to_string_lossy), "name": name});
    let r = browser(c, cookie, "POST", "/api/agents", Some(&body.to_string()));
    assert_eq!(r.status, 201, "{}", r.body);
    r.json()["id"].as_str().unwrap().to_string()
}

/// Spelled as the system does: with a short name in it (`RUNNER~1`) a plain file looks like
/// a link.
fn folder(c: &TestCore, name: &str) -> PathBuf {
    let dir = c.home().join(name);
    fs::create_dir_all(&dir).unwrap();
    let real = fs::canonicalize(&dir).unwrap();
    hub_platform::normalize_dir(&real.to_string_lossy(), &c.home()).unwrap()
}

fn claude(c: &TestCore, cookie: &str, name: &str) -> (String, PathBuf) {
    let dir = folder(c, name);
    let id = add(c, cookie, "claude", Some(&dir), name);
    (id, dir.join("CLAUDE.md"))
}

fn prompts(c: &TestCore, cookie: &str) -> Vec<Value> {
    let r = browser(c, cookie, "GET", PROMPTS, None);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.all("cache-control"), ["no-store"]);
    r.json()["prompts"].as_array().unwrap().clone()
}

fn prompt(c: &TestCore, cookie: &str, id: &str) -> Value {
    let all = prompts(c, cookie);
    all.iter().find(|p| p["id"] == id).unwrap().clone()
}

fn stat(c: &TestCore, cookie: &str, path: &Value) -> Value {
    let body = json!({ "paths": [path] }).to_string();
    let r = browser(c, cookie, "POST", "/api/files/stat", Some(&body));
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["items"][0].clone()
}

#[cfg(unix)]
fn is_root(c: &TestCore) -> bool {
    use std::os::unix::fs::MetadataExt;
    fs::metadata(c.home()).unwrap().uid() == 0
}

#[test]
fn every_prompt_is_read_as_it_is() {
    let (c, cookie) = core();
    let (full, full_path) = claude(&c, &cookie, "a-full");
    let (_, none_path) = claude(&c, &cookie, "b-none");
    let (empty, empty_path) = claude(&c, &cookie, "c-empty");
    let text = "\u{feff}# Rules\r\nuse 中文\nlast\r\n";
    fs::write(&full_path, text).unwrap();
    fs::write(&empty_path, "").unwrap();

    let all = prompts(&c, &cookie);
    assert_eq!(all.len(), 3);
    assert_eq!(
        all[0],
        json!({
            "id": full,
            "name": "a-full",
            "path": full_path.to_string_lossy(),
            "linkTo": null,
            "state": "ok",
            "error": null,
            "size": text.len(),
            "mtime": stat(&c, &cookie, &all[0]["path"])["mtime"],
            "content": text,
            "hash": hash(text.as_bytes()),
            "maxBytes": null,
            "instead": null,
            "overrides": null,
            "sharedWith": [],
        })
    );
    assert_eq!(all[1]["path"], json!(none_path.to_string_lossy()));
    assert_eq!(all[1]["state"], "ok");
    for key in ["error", "size", "mtime", "content", "hash"] {
        assert_eq!(all[1][key], json!(null), "{key}");
    }
    assert_eq!(all[2]["id"], json!(empty));
    assert_eq!(all[2]["content"], "");
    assert_eq!(all[2]["hash"], json!(hash(b"")));
    assert_eq!(all[2]["size"], 0);
    let log = fs::read_to_string(c.data_dir().join("logs").join("core.log")).unwrap_or_default();
    assert!(!log.contains("Rules"), "{log}");
}

#[test]
fn what_cannot_be_read_is_said_of_it_alone() {
    let (c, cookie) = core();
    let (good, path) = claude(&c, &cookie, "good");
    fs::write(&path, "fine").unwrap();
    let mut want = vec![];
    for (name, bytes, error) in [
        ("latin", b"caf\xe9".to_vec(), "it is not UTF-8 text"),
        ("binary", b"a\0b".to_vec(), "it is not a text file"),
        ("large", vec![b'a'; LIMIT + 1], "it is larger than 512 KiB"),
    ] {
        let (id, path) = claude(&c, &cookie, name);
        fs::write(&path, bytes).unwrap();
        want.push((id, error));
    }
    let (dir, path) = claude(&c, &cookie, "dir");
    fs::create_dir(&path).unwrap();
    want.push((dir, "it is not a file"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let (id, path) = claude(&c, &cookie, "fifo");
        let made = std::process::Command::new("mkfifo").arg(&path).status();
        assert!(made.unwrap().success());
        want.push((id, "it is not a file"));
        if !is_root(&c) {
            let (id, path) = claude(&c, &cookie, "closed");
            fs::write(&path, "secret").unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o200)).unwrap();
            want.push((id, "permission denied"));
        }
    }

    for (id, error) in want {
        let p = prompt(&c, &cookie, &id);
        assert_eq!(p["state"], "unreadable", "{p}");
        assert_eq!(p["error"], error);
        assert_eq!((&p["content"], &p["hash"]), (&json!(null), &json!(null)));
        let stat = stat(&c, &cookie, &p["path"]);
        assert_eq!(p["mtime"], stat["mtime"], "{p}");
        assert_eq!(p["size"], stat["size"], "{p}");
    }
    assert_eq!(prompt(&c, &cookie, &good)["content"], "fine");
}

fn put_url(id: &str) -> String {
    format!("/api/agents/{id}/prompt")
}

fn put(c: &TestCore, cookie: &str, id: &str, base: Value, content: Value) -> Resp {
    let body = json!({"base": base, "content": content}).to_string();
    browser(c, cookie, "PUT", &put_url(id), Some(&body))
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn editor_save(path: &Path, old: &str, insert: &str) -> String {
    let new = format!("{insert}{old}");
    let sum = new.encode_utf16().fold(2_166_136_261u32, |h, unit| {
        (h ^ u32::from(unit)).wrapping_mul(16_777_619)
    });
    json!({
        "path": path.to_string_lossy(),
        "base": hash(old.as_bytes()),
        "encoding": "utf-8",
        "eol": "lf",
        "changes": [{"from": 0, "to": 0, "insert": insert}],
        "check": {"length": new.encode_utf16().count(), "sum": sum},
    })
    .to_string()
}

#[test]
fn the_editor_and_a_prompt_take_turns() {
    let (c, cookie) = core();
    let (id, path) = claude(&c, &cookie, "work");
    let mut old = "line\n".repeat(100_000);
    fs::write(&path, &old).unwrap();
    for round in 0..5 {
        let edit = editor_save(&path, &old, &format!("e{round}"));
        let mine = format!("p{round}{old}");
        let (edited, written) = std::thread::scope(|s| {
            let edited = s.spawn(|| {
                let headers = [
                    ("Cookie", &*cookie),
                    ("Content-Type", "application/octet-stream"),
                    ("X-Alweice-Upload", "1"),
                ];
                c.req("PUT", "/api/files/edit", &headers, Some(&edit))
            });
            let written =
                s.spawn(|| put(&c, &cookie, &id, json!(hash(old.as_bytes())), json!(mine)));
            (edited.join().unwrap(), written.join().unwrap())
        });
        let (lost, want) = if edited.status == 200 {
            (&written, format!("e{round}{old}"))
        } else {
            assert_eq!(written.status, 200, "{}", written.body);
            (&edited, mine)
        };
        assert_error(lost, 409, "CHANGED");
        assert!(fs::read(&path).unwrap() == want.as_bytes());
        old = want;
    }
    assert_eq!(names_in(path.parent().unwrap()), ["CLAUDE.md"]);
}
