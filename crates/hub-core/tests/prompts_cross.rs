#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::machines::browser;
use common::{Resp, TestCore, sign_in};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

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
