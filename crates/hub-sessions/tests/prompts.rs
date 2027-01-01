#![cfg(feature = "testing")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::machines::browser;
use common::{JSON, Resp, TestCore, sign_in};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const PROMPTS: &str = "/api/agents/prompts";
const LIMIT: usize = 512 * 1024;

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

/// Spelled as the system does: with a short name in the path (`C:\Users\RUNNER~1`) a plain file
/// looks like a link.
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

/// `false` where Windows does not let this user make a link.
fn link(target: &Path, at: &Path) -> bool {
    match hub_platform::make_link(&target.to_string_lossy(), at) {
        Ok(()) => true,
        Err(e) if e.kind() == std::io::ErrorKind::Unsupported => {
            eprintln!("skipped: no right to make links here");
            false
        }
        Err(e) => panic!("{e}"),
    }
}

fn put_url(id: &str) -> String {
    format!("/api/agents/{id}/prompt")
}

fn put(c: &TestCore, cookie: &str, id: &str, base: Value, content: Value) -> Resp {
    let body = json!({"base": base, "content": content}).to_string();
    browser(c, cookie, "PUT", &put_url(id), Some(&body))
}

fn assert_written(c: &TestCore, cookie: &str, r: &Resp, id: &str, path: &Path, want: Option<&str>) {
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.all("cache-control"), ["no-store"]);
    let there = fs::read(path).ok();
    assert_eq!(there.as_deref(), want.map(str::as_bytes));
    let answer = r.json()["prompt"].clone();
    assert_eq!(answer["content"], json!(want));
    assert_eq!(answer["hash"], json!(want.map(|w| hash(w.as_bytes()))));
    assert_eq!(answer, prompt(c, cookie, id));
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn contents_under(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut all: Vec<_> = common::files_under(dir)
        .into_iter()
        .filter(|p| !p.to_string_lossy().contains("hub.db") && !p.ends_with("core.log"))
        .map(|p| (p.clone(), fs::read(&p).unwrap()))
        .collect();
    all.sort();
    all
}

#[test]
fn a_prompt_is_saved_as_it_was_sent() {
    let (c, cookie) = core();
    let (id, path) = claude(&c, &cookie, "work");
    let (_, other) = claude(&c, &cookie, "other");
    fs::write(&path, "old").unwrap();
    fs::write(&other, "old").unwrap();
    let new = "\u{feff}one\r\ntwo\n中文";
    let r = put(&c, &cookie, &id, json!(hash(b"old")), json!(new));
    assert_written(&c, &cookie, &r, &id, &path, Some(new));
    assert_eq!(names_in(path.parent().unwrap()), ["CLAUDE.md"]);
    assert_eq!(fs::read(&other).unwrap(), b"old");

    let r = put(&c, &cookie, &id, json!(hash(b"old")), json!(new));
    assert_error(&r, 409, "CHANGED");
    assert_eq!(fs::read(&path).unwrap(), new.as_bytes());
    let log = fs::read_to_string(c.data_dir().join("logs").join("core.log")).unwrap_or_default();
    assert!(!log.contains("中文"), "{log}");
}

#[test]
fn a_prompt_changed_since_is_left_alone() {
    let (c, cookie) = core();
    let (id, path) = claude(&c, &cookie, "work");
    let mine = json!(hash(b"mine"));
    let refused = |base: &Value, content: Value| {
        let before = fs::read(&path).ok();
        let r = put(&c, &cookie, &id, base.clone(), content);
        assert_error(&r, 409, "CHANGED");
        assert_eq!(fs::read(&path).ok(), before);
    };
    let there = [Some(b"theirs".to_vec()), None, Some(vec![b'a'; LIMIT + 1])];
    for now in there {
        match now {
            Some(bytes) => fs::write(&path, bytes).unwrap(),
            None => fs::remove_file(&path).unwrap(),
        }
        refused(&mine, json!("new"));
        refused(&mine, json!(null));
    }
    refused(&json!(null), json!("new"));
    assert_eq!(names_in(path.parent().unwrap()), ["CLAUDE.md"]);

    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    refused(&mine, json!("new"));
    refused(&mine, json!(null));
    assert!(path.is_dir());
}

#[test]
fn what_the_hub_keeps_is_never_written() {
    let (c, cookie) = core();
    let kept = c.data_dir().join("notes.md");
    fs::write(&kept, "kept").unwrap();
    let inside = c.data_dir().join("inside");
    fs::create_dir(&inside).unwrap();
    fs::write(inside.join("CLAUDE.md"), "kept").unwrap();
    let (file, file_path) = claude(&c, &cookie, "file");
    if !link(&kept, &file_path) {
        return;
    }
    let (dangling, dangling_path) = claude(&c, &cookie, "dangling");
    assert!(link(&c.data_dir().join("new.md"), &dangling_path));
    let at = c.home().join("linked");
    assert!(link(&inside, &at));
    let dir = add(&c, &cookie, "claude", Some(&at), "linked");

    let before = contents_under(&c.data_dir());
    let base = json!(hash(b"kept"));
    for (id, base, content) in [
        (&file, &base, json!("new")),
        (&file, &base, json!(null)),
        (&dir, &base, json!("new")),
        (&dir, &base, json!(null)),
        (&dangling, &json!(null), json!("new")),
        (&dangling, &base, json!(null)),
    ] {
        let r = put(&c, &cookie, id, base.clone(), content);
        assert_error(&r, 403, "PATH_LOCKED");
    }
    assert_eq!(contents_under(&c.data_dir()), before);
}

#[test]
fn writing_takes_a_signed_in_browser() {
    let (c, cookie) = core();
    let (id, path) = claude(&c, &cookie, "work");
    let url = put_url(&id);
    let body = json!({"base": null, "content": "new"}).to_string();
    let send =
        |headers: &[(&str, &str)]| c.req("PUT", &url, &[headers, &[JSON]].concat(), Some(&body));
    assert_eq!(send(&[]).status, 401);
    let bearer = ("Authorization", &*c.bearer());
    assert_error(&send(&[bearer]), 403, "BROWSER_ONLY");
    let r = c.req("POST", "/api/lock", &[("Cookie", &cookie), JSON], None);
    assert_eq!(r.status, 204, "{}", r.body);
    assert_error(&send(&[("Cookie", &cookie)]), 423, "LOCKED");
    assert!(!path.exists());
    assert_eq!(send(&[bearer, ("X-Alweice-Via", "browser")]).status, 200);
    assert_eq!(fs::read(&path).unwrap(), b"new");
}
