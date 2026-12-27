//! Each agent's system prompt (PRD-65) over real HTTP: reading them all (`GET
//! /api/agents/prompts`) and writing one (`PUT /api/agents/{id}/prompt`), and the same on another
//! machine through the forward.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::machines::{browser, connect_route, connect_to, route_to};
use common::remote::ok_remote;
use common::{JSON, Resp, TestCore, sign_in};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const PROMPTS: &str = "/api/agents/prompts";
const REMOTE_PROMPTS: &str = "/api/machines/m1/api/agents/prompts";
const LIMIT: usize = 512 * 1024;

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

/// What `/api/files/stat` says of `path`.
fn stat(c: &TestCore, cookie: &str, path: &Value) -> Value {
    let body = json!({ "paths": [path] }).to_string();
    let r = browser(c, cookie, "POST", "/api/files/stat", Some(&body));
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["items"][0].clone()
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
        // `stat` leaves out the size of a folder.
        assert_eq!(p["size"], stat["size"], "{p}");
    }
    assert_eq!(prompt(&c, &cookie, &good)["content"], "fine");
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

#[test]
fn this_cores_token_never_reads_a_remote() {
    let (a, cookie) = core();
    let remote = ok_remote(&a);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    let bearer = ("Authorization", &*a.bearer());
    for headers in [&[bearer][..], &[bearer, ("X-Alweice-Via", "browser")]] {
        let r = a.req("GET", REMOTE_PROMPTS, headers, None);
        assert_error(&r, 403, "BROWSER_ONLY");
    }
    assert_eq!(a.req("GET", REMOTE_PROMPTS, &[], None).status, 401);
    assert!(remote.seen_at(PROMPTS).is_empty());
    let r = browser(&a, &cookie, "GET", REMOTE_PROMPTS, None);
    assert_eq!(r.status, 200, "{}", r.body);
    let seen = remote.seen_at(PROMPTS);
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].header("x-alweice-via"), Some("browser"));
}

#[test]
fn a_browser_reads_another_cores_prompts() {
    let (a, cookie) = core();
    let (b, b_cookie) = core();
    connect_to(&a, "m1", &b);
    let (id, path) = claude(&b, &b_cookie, "theirs");
    fs::write(&path, "over there").unwrap();
    let r = browser(&a, &cookie, "GET", REMOTE_PROMPTS, None);
    assert_eq!(r.status, 200, "{}", r.body);
    let all = r.json()["prompts"].clone();
    assert_eq!(all.as_array().unwrap().len(), 1);
    assert_eq!(
        (&all[0]["id"], &all[0]["content"]),
        (&json!(id), &json!("over there"))
    );
    assert_eq!(prompts(&a, &cookie), Vec::<Value>::new());
}

/// The answer to a `PUT` that says its body is `len` bytes. None of it is sent: the core turns it
/// away before reading, and closing on unread bytes could lose the answer.
fn put_declared(c: &TestCore, cookie: &str, url: &str, len: usize) -> Resp {
    let len = len.to_string();
    let headers = [("Cookie", cookie), JSON, ("Content-Length", &*len)];
    c.req("PUT", url, &headers, None)
}

#[test]
fn a_whole_prompt_goes_to_a_remote() {
    const PROMPT: &str = "/api/agents/x/prompt";
    let (a, cookie) = core();
    let remote = ok_remote(&a);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    let url = |path: &str| format!("/api/machines/m1{path}");
    let whole = "x".repeat(200 * 1024);
    let r = browser(&a, &cookie, "PUT", &url(PROMPT), Some(&whole));
    assert_eq!(r.status, 200, "{}", r.body);
    let seen = remote.seen_at(PROMPT);
    assert_eq!(seen.len(), 1);
    assert!(seen[0].body == whole);
    assert_eq!(seen[0].header("x-alweice-via"), Some("browser"));

    for (path, len) in [
        (PROMPT, 1024 * 1024 + 1),
        ("/api/agents/x", 65 * 1024),
        ("/api/agents/x/prompts", 65 * 1024),
    ] {
        let r = put_declared(&a, &cookie, &url(path), len);
        assert_error(&r, 413, "PAYLOAD_TOO_LARGE");
    }
    // Connecting asks the remote other things.
    let seen = remote.seen();
    let agents = seen.iter().filter(|s| s.path.starts_with("/api/agents/x"));
    assert_eq!(agents.count(), 1);
}

#[test]
fn this_cores_token_never_writes_on_a_remote() {
    let (a, _) = core();
    let remote = ok_remote(&a);
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    let url = "/api/machines/m1/api/agents/x/prompt";
    let bearer = ("Authorization", &*a.bearer());
    for headers in [
        &[bearer, JSON][..],
        &[bearer, JSON, ("X-Alweice-Via", "browser")],
    ] {
        assert_error(&a.req("PUT", url, headers, Some("{}")), 403, "BROWSER_ONLY");
    }
    assert!(remote.seen_at("/api/agents/x/prompt").is_empty());
}
