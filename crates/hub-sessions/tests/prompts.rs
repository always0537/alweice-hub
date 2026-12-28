//! Each agent's system prompt (PRD-65) over real HTTP: reading them all (`GET
//! /api/agents/prompts`) and writing one (`PUT /api/agents/{id}/prompt`). Those of another
//! machine, through the forward, and those that need the file routes are tested in hub-core.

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

/// A core with a password, and the cookie of a browser signed in to it.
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

/// Registers an agent; its id.
fn add(c: &TestCore, cookie: &str, kind: &str, dir: Option<&Path>, name: &str) -> String {
    let body = json!({"kind": kind, "dir": dir.map(Path::to_string_lossy), "name": name});
    let r = browser(c, cookie, "POST", "/api/agents", Some(&body.to_string()));
    assert_eq!(r.status, 201, "{}", r.body);
    r.json()["id"].as_str().unwrap().to_string()
}

/// A new folder in the home folder, spelled as the system does: with a short name in it (`C:\
/// Users\RUNNER~1`) a plain file looks like a link.
fn folder(c: &TestCore, name: &str) -> PathBuf {
    let dir = c.home().join(name);
    fs::create_dir_all(&dir).unwrap();
    let real = fs::canonicalize(&dir).unwrap();
    hub_platform::normalize_dir(&real.to_string_lossy(), &c.home()).unwrap()
}

/// A registered Claude Code agent in a folder of its own, `name` for both: its id and its prompt's
/// path.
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

/// A link at `at` to `target`; `false` (said why) where Windows does not let this user make one.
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

#[cfg(unix)]
fn is_root(c: &TestCore) -> bool {
    use std::os::unix::fs::MetadataExt;
    fs::metadata(c.home()).unwrap().uid() == 0
}

#[test]
fn every_agent_of_a_known_kind_is_listed() {
    let (c, cookie) = core();
    // No CLI is on PATH and nobody is signed in.
    add(&c, &cookie, "codex", None, "zeta");
    add(&c, &cookie, "agy", None, "Beta");
    add(&c, &cookie, "claude", None, "alpha");
    c.db()
        .execute(
            "INSERT INTO agents (id, kind, dir, dir_key, name, name_key)
             VALUES ('gone1', 'gone', NULL, '', 'middle', 'middle')",
            [],
        )
        .unwrap();
    let listed = browser(&c, &cookie, "GET", "/api/agents", None).json();
    let ids: Vec<&Value> = listed["agents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| &a["id"])
        .filter(|id| **id != "gone1")
        .collect();
    let all = prompts(&c, &cookie);
    assert_eq!(all.iter().map(|p| &p["id"]).collect::<Vec<_>>(), ids);
    let names: Vec<&Value> = all.iter().map(|p| &p["name"]).collect();
    assert_eq!(names, ["alpha", "Beta", "zeta"]);
    assert_eq!(all[1]["maxBytes"], 24_000);
}

#[test]
fn a_prompt_of_the_largest_size_is_read() {
    let (c, cookie) = core();
    let (id, path) = claude(&c, &cookie, "work");
    fs::write(&path, vec![b'a'; LIMIT]).unwrap();
    let p = prompt(&c, &cookie, &id);
    assert_eq!((&p["state"], &p["size"]), (&json!("ok"), &json!(LIMIT)));
    assert_eq!(p["content"].as_str().unwrap().len(), LIMIT);
}

#[test]
fn a_folder_that_is_not_there() {
    let (c, cookie) = core();
    let (picked, path) = claude(&c, &cookie, "picked");
    fs::remove_dir(path.parent().unwrap()).unwrap();
    let default = add(&c, &cookie, "claude", None, "default");
    let p = prompt(&c, &cookie, &picked);
    assert_eq!(p["state"], "folder_missing");
    assert_eq!(p["path"], json!(path.to_string_lossy()));
    for key in ["error", "size", "mtime", "content", "hash"] {
        assert_eq!(p[key], json!(null), "{key}");
    }
    let p = prompt(&c, &cookie, &default);
    assert_eq!((&p["state"], &p["content"]), (&json!("ok"), &json!(null)));
}

#[test]
fn a_link_is_followed_and_told() {
    let (c, cookie) = core();
    let shared = folder(&c, "shared");
    let (plain, plain_path) = claude(&c, &cookie, "plain");
    fs::write(&plain_path, "plain").unwrap();
    assert_eq!(prompt(&c, &cookie, &plain)["linkTo"], json!(null));

    let (file, file_path) = claude(&c, &cookie, "file");
    let target = shared.join("rules.md");
    fs::write(&target, "rules").unwrap();
    if !link(&target, &file_path) {
        return;
    }
    let p = prompt(&c, &cookie, &file);
    assert_eq!(p["linkTo"], json!(target.to_string_lossy()));
    assert_eq!(p["path"], json!(file_path.to_string_lossy()));
    assert_eq!(p["content"], "rules");

    let (dangling, dangling_path) = claude(&c, &cookie, "dangling");
    let gone = shared.join("gone.md");
    assert!(link(&gone, &dangling_path));
    let p = prompt(&c, &cookie, &dangling);
    assert_eq!(p["linkTo"], json!(gone.to_string_lossy()));
    assert_eq!((&p["state"], &p["content"]), (&json!("ok"), &json!(null)));

    let real = folder(&c, "real");
    fs::write(real.join("CLAUDE.md"), "in a linked folder").unwrap();
    let at = shared.with_file_name("linked");
    assert!(link(&real, &at));
    let id = add(&c, &cookie, "claude", Some(&at), "linked");
    let p = prompt(&c, &cookie, &id);
    let want = real.join("CLAUDE.md");
    assert_eq!(p["linkTo"], json!(want.to_string_lossy()));
    assert_eq!(p["path"], json!(at.join("CLAUDE.md").to_string_lossy()));
    assert_eq!(p["content"], "in a linked folder");
}

#[test]
fn agents_with_one_file_name_each_other() {
    let (c, cookie) = core();
    let (first, path) = claude(&c, &cookie, "first");
    fs::write(&path, "both").unwrap();
    let (second, second_path) = claude(&c, &cookie, "second");
    let (third, third_path) = claude(&c, &cookie, "third");
    fs::write(&third_path, "both").unwrap();
    if !link(&path, &second_path) {
        return;
    }
    let shared = |id: &str| prompt(&c, &cookie, id)["sharedWith"].clone();
    assert_eq!(shared(&first), json!([second]));
    assert_eq!(shared(&second), json!([first]));
    assert_eq!(shared(&third), json!([]));
}

#[test]
fn whether_codex_reads_another_file_instead() {
    let (c, cookie) = core();
    let dir = folder(&c, "codex-dir");
    let id = add(&c, &cookie, "codex", Some(&dir), "codex");
    let instead = dir.join("AGENTS.override.md");
    for (text, overrides) in [
        (None, false),
        (Some(" \r\n\t\n"), false),
        (Some("\nuse this"), true),
    ] {
        if let Some(text) = text {
            fs::write(&instead, text).unwrap();
        }
        let p = prompt(&c, &cookie, &id);
        assert_eq!(p["path"], json!(dir.join("AGENTS.md").to_string_lossy()));
        assert_eq!(p["instead"], json!(instead.to_string_lossy()));
        assert_eq!(p["overrides"], json!(overrides), "{text:?}");
    }
    for (kind, name) in [("claude", "c"), ("agy", "a")] {
        let id = add(&c, &cookie, kind, None, name);
        let p = prompt(&c, &cookie, &id);
        let both = (&p["instead"], &p["overrides"]);
        assert_eq!(both, (&json!(null), &json!(null)), "{kind}");
    }
}

#[test]
fn reading_takes_a_signed_in_browser() {
    let (c, cookie) = core();
    claude(&c, &cookie, "work");
    let get = |headers: &[(&str, &str)]| c.req("GET", PROMPTS, headers, None);
    assert_eq!(get(&[]).status, 401);
    let bearer = ("Authorization", &*c.bearer());
    assert_error(&get(&[bearer]), 403, "BROWSER_ONLY");
    assert_eq!(get(&[bearer, ("X-Alweice-Via", "browser")]).status, 200);
    let r = c.req("POST", "/api/lock", &[("Cookie", &cookie), JSON], None);
    assert_eq!(r.status, 204, "{}", r.body);
    assert_error(&get(&[("Cookie", &cookie)]), 423, "LOCKED");
}

/// The answer to a `PUT` that says its body is `len` bytes. None of it is sent: the core turns it
/// away before reading, and closing on unread bytes could lose the answer.
fn put_declared(c: &TestCore, cookie: &str, url: &str, len: usize) -> Resp {
    let len = len.to_string();
    let headers = [("Cookie", cookie), JSON, ("Content-Length", &*len)];
    c.req("PUT", url, &headers, None)
}

fn put_url(id: &str) -> String {
    format!("/api/agents/{id}/prompt")
}

fn put(c: &TestCore, cookie: &str, id: &str, base: Value, content: Value) -> Resp {
    let body = json!({"base": base, "content": content}).to_string();
    browser(c, cookie, "PUT", &put_url(id), Some(&body))
}

/// The answer is `200` with the agent's prompt as `GET` gives it now, and the file at `path` holds
/// `want`.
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

/// What is in every file under `dir`.
fn contents_under(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut all: Vec<_> = common::files_under(dir)
        .into_iter()
        // The database and the log change by themselves.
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

    // The same request again: the file is not the one it was made to any more.
    let r = put(&c, &cookie, &id, json!(hash(b"old")), json!(new));
    assert_error(&r, 409, "CHANGED");
    assert_eq!(fs::read(&path).unwrap(), new.as_bytes());
    let log = fs::read_to_string(c.data_dir().join("logs").join("core.log")).unwrap_or_default();
    assert!(!log.contains("中文"), "{log}");
}

#[test]
fn a_prompt_that_is_not_there_is_made() {
    let (c, cookie) = core();
    let (picked, path) = claude(&c, &cookie, "picked");
    let r = put(&c, &cookie, &picked, json!(null), json!("new"));
    assert_written(&c, &cookie, &r, &picked, &path, Some("new"));
    let default = add(&c, &cookie, "codex", None, "default");
    let dir = c.home().join(".codex");
    assert!(!dir.exists());
    let r = put(&c, &cookie, &default, json!(null), json!(""));
    assert_written(&c, &cookie, &r, &default, &dir.join("AGENTS.md"), Some(""));
    let r = put(&c, &cookie, &default, json!(null), json!("again"));
    assert_error(&r, 409, "CHANGED");
    assert_eq!(fs::read(dir.join("AGENTS.md")).unwrap(), b"");
}

#[test]
fn a_prompt_is_deleted() {
    let (c, cookie) = core();
    let (id, path) = claude(&c, &cookie, "work");
    fs::write(&path, "old").unwrap();
    let r = put(&c, &cookie, &id, json!(hash(b"old")), json!(null));
    assert_written(&c, &cookie, &r, &id, &path, None);
    assert_eq!(names_in(path.parent().unwrap()), Vec::<String>::new());

    let target = folder(&c, "shared").join("rules.md");
    fs::write(&target, "rules").unwrap();
    if !link(&target, &path) {
        return;
    }
    let r = put(&c, &cookie, &id, json!(hash(b"rules")), json!(null));
    assert_written(&c, &cookie, &r, &id, &target, None);
    assert_eq!(
        r.json()["prompt"]["linkTo"],
        json!(target.to_string_lossy())
    );
    assert!(fs::symlink_metadata(&path).unwrap().is_symlink());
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

    // A folder has taken the name.
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    refused(&mine, json!("new"));
    refused(&mine, json!(null));
    assert!(path.is_dir());
}

#[test]
fn a_picked_folder_is_never_made_again() {
    let (c, cookie) = core();
    let (id, path) = claude(&c, &cookie, "work");
    fs::remove_dir(path.parent().unwrap()).unwrap();
    for (base, content) in [
        (json!(null), json!("new")),
        (json!(hash(b"old")), json!("new")),
        (json!(hash(b"old")), json!(null)),
    ] {
        let r = put(&c, &cookie, &id, base, content);
        assert_error(&r, 409, "FOLDER_MISSING");
        let message = &r.json()["error"]["message"];
        assert_eq!(message, "this agent's folder is missing");
    }
    assert!(!path.parent().unwrap().exists());
}

#[test]
fn a_bad_write() {
    let (c, cookie) = core();
    let (id, path) = claude(&c, &cookie, "work");
    fs::write(&path, "old").unwrap();
    let base = hash(b"old");
    for body in [
        json!({ "base": base }),
        json!({"content": "new"}),
        json!({"base": 1, "content": "new"}),
        json!({"base": base, "content": ["new"]}),
        json!({"base": null, "content": null}),
        json!({"base": base, "content": "a\0b"}),
        json!([]),
    ] {
        let r = browser(&c, &cookie, "PUT", &put_url(&id), Some(&body.to_string()));
        assert_eq!((r.status, &*r.code()), (400, "BAD_REQUEST"), "{body}");
    }
    let r = browser(&c, &cookie, "PUT", &put_url(&id), Some("not json"));
    assert_error(&r, 400, "BAD_REQUEST");
    let r = put(&c, &cookie, &id, json!(base), json!("a\0b"));
    assert_eq!(r.json()["error"]["message"], "it is not a text file");

    let over = "a".repeat(LIMIT + 1);
    let r = put(&c, &cookie, &id, json!(base), json!(over));
    assert_error(&r, 400, "TOO_BIG");
    assert_eq!(r.json()["error"]["message"], "it is larger than 512 KiB");
    assert_eq!(fs::read(&path).unwrap(), b"old");

    let r = put(&c, &cookie, &id, json!(base), json!(over[1..]));
    assert_written(&c, &cookie, &r, &id, &path, Some(&over[1..]));
}

#[test]
fn an_agent_that_is_not_known() {
    let (c, cookie) = core();
    c.db()
        .execute(
            "INSERT INTO agents (id, kind, dir, dir_key, name, name_key)
             VALUES ('gone1', 'gone', NULL, '', 'old', 'old')",
            [],
        )
        .unwrap();
    for id in ["nope", "gone1"] {
        let r = put(&c, &cookie, id, json!(null), json!("new"));
        assert_error(&r, 404, "NOT_FOUND");
    }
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
fn a_read_only_prompt_stays() {
    let (c, cookie) = core();
    #[cfg(unix)]
    if is_root(&c) {
        return;
    }
    let (id, path) = claude(&c, &cookie, "work");
    fs::write(&path, "old").unwrap();
    set_read_only(&path, true);
    let answers = [json!("new"), json!(null)]
        .map(|content| put(&c, &cookie, &id, json!(hash(b"old")), content));
    let there = fs::read(&path);
    let names = names_in(path.parent().unwrap());
    if path.exists() {
        set_read_only(&path, false);
    }
    for r in answers {
        assert_error(&r, 400, "PERMISSION_DENIED");
    }
    assert_eq!(there.unwrap(), b"old");
    assert_eq!(names, ["CLAUDE.md"]);
}

#[test]
fn a_link_stays_a_link() {
    let (c, cookie) = core();
    let (id, path) = claude(&c, &cookie, "work");
    let (other, other_path) = claude(&c, &cookie, "other");
    fs::write(&other_path, "old").unwrap();
    if !link(&other_path, &path) {
        return;
    }
    let r = put(&c, &cookie, &id, json!(hash(b"old")), json!("new"));
    assert_written(&c, &cookie, &r, &id, &other_path, Some("new"));
    assert_eq!(r.json()["prompt"]["sharedWith"], json!([other]));
    assert!(fs::symlink_metadata(&path).unwrap().is_symlink());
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

#[test]
fn how_much_a_write_may_hold() {
    let (c, cookie) = core();
    let (id, path) = claude(&c, &cookie, "work");
    let big = "a".repeat(200 * 1024);
    let r = put(&c, &cookie, &id, json!(null), json!(big));
    assert_written(&c, &cookie, &r, &id, &path, Some(&big));
    let r = put_declared(&c, &cookie, &put_url(&id), 1024 * 1024 + 1);
    assert_error(&r, 413, "PAYLOAD_TOO_LARGE");
    assert_eq!(fs::read(&path).unwrap(), big.as_bytes());
}
