//! A change may come as several events, and on Windows a first-level folder is watched with
//! everything under it: wait for one event naming the path, never count events.

#![cfg(feature = "testing")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::{JSON, Resp, Socket, TestCore, next, sign_in, try_connect};
use serde_json::{Value, json};

const VIA: (&str, &str) = ("X-Alweice-Via", "browser");
const WATCH: &str = "/api/files/watch";

fn core() -> (TestCore, String) {
    let c = common::start();
    c.set_password(common::live::PASSWORD);
    let cookie = sign_in(&c);
    (c, cookie)
}

fn folder(c: &TestCore, name: &str) -> PathBuf {
    let dir = c.home().join(name);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn shown(c: &TestCore, path: &Path) -> String {
    hub_platform::normalize_dir(&path.to_string_lossy(), &c.home())
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

fn post(c: &TestCore, headers: &[(&str, &str)], body: &str) -> Resp {
    let mut headers = headers.to_vec();
    headers.push(JSON);
    c.req("POST", WATCH, &headers, Some(body))
}

fn subscribe(c: &TestCore, cookie: &str, paths: &[&Path], lease: Option<&str>) -> Value {
    let paths: Vec<String> = paths.iter().map(|p| p.to_string_lossy().into()).collect();
    let mut body = json!({ "paths": paths });
    if let Some(lease) = lease {
        body["lease"] = json!(lease);
    }
    let r = post(c, &[("Cookie", cookie)], &body.to_string());
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()
}

fn lease_of(answer: &Value) -> String {
    answer["lease"].as_str().unwrap().to_string()
}

fn events(c: &TestCore) -> Socket {
    let since = c.state().bus.seq();
    try_connect(
        c,
        &format!("since={since}"),
        &[("Authorization", &c.bearer())],
    )
    .unwrap_or_else(|e| panic!("{e:?}"))
}

fn changed(socket: &mut Socket, path: &str) -> Value {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        assert!(Instant::now() < deadline, "no files.changed with {path}");
        let message = next(socket);
        if message["type"] == "files.changed"
            && message["data"]["paths"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p == path)
        {
            return message;
        }
    }
}

#[test]
fn only_a_browser_may_subscribe() {
    let (c, _) = core();
    let body = json!({ "paths": [c.home()] }).to_string();
    let bearer = c.bearer();
    let r = post(&c, &[("Authorization", &bearer)], &body);
    assert_eq!(r.status, 403, "{}", r.body);
    assert_eq!(r.code(), "BROWSER_ONLY");
    let r = post(&c, &[("Authorization", &bearer), VIA], &body);
    assert_eq!(r.status, 200, "{}", r.body);
    let r = post(&c, &[], &body);
    assert_eq!(r.status, 401, "{}", r.body);
}

#[test]
fn a_new_file_in_a_watched_folder_changes_the_folder() {
    let (c, cookie) = core();
    let d = folder(&c, "proj");
    subscribe(&c, &cookie, &[&d], None);
    let mut socket = events(&c);
    fs::write(d.join("new.md"), "x").unwrap();
    let message = changed(&mut socket, &shown(&c, &d));
    assert_eq!(message["machine"], "local");
    assert_eq!(message["session"], Value::Null);
    assert_eq!(message["data"], json!({ "paths": [shown(&c, &d)] }));
}

#[test]
fn a_watched_file_rewritten_changes_it() {
    let (c, cookie) = core();
    let d = folder(&c, "proj");
    let f = d.join("f.md");
    fs::write(&f, "one").unwrap();
    fs::write(d.join("other.md"), "one").unwrap();
    subscribe(&c, &cookie, &[&f], None);
    let mut socket = events(&c);
    fs::write(d.join("other.md"), "two").unwrap();
    fs::write(&f, "two").unwrap();
    changed(&mut socket, &shown(&c, &f));
}

#[test]
fn a_missing_path_is_watched_and_changes_when_it_appears() {
    let (c, cookie) = core();
    let d = folder(&c, "proj");
    let new = d.join("new.md");
    let answer = subscribe(&c, &cookie, &[&new], None);
    assert_eq!(answer["watching"], json!([shown(&c, &new)]));
    let mut socket = events(&c);
    fs::write(&new, "x").unwrap();
    changed(&mut socket, &shown(&c, &new));
}

#[test]
fn a_file_removed_and_renamed_over_changes() {
    let (c, cookie) = core();
    let d = folder(&c, "proj");
    let f = d.join("f.md");
    fs::write(&f, "one").unwrap();
    fs::write(d.join("f.md.tmp"), "two").unwrap();
    subscribe(&c, &cookie, &[&f], None);
    let mut socket = events(&c);
    fs::remove_file(&f).unwrap();
    fs::rename(d.join("f.md.tmp"), &f).unwrap();
    changed(&mut socket, &shown(&c, &f));
}

#[test]
fn a_folder_that_appears_is_watched_itself_after_the_renewal() {
    let (c, cookie) = core();
    let d = folder(&c, "proj");
    let sub = d.join("sub");
    let lease = lease_of(&subscribe(&c, &cookie, &[&sub], None));
    let mut socket = events(&c);
    fs::create_dir(&sub).unwrap();
    changed(&mut socket, &shown(&c, &sub));
    subscribe(&c, &cookie, &[&sub], Some(&lease));
    fs::write(sub.join("x.md"), "x").unwrap();
    changed(&mut socket, &shown(&c, &sub));
}

#[cfg(windows)]
#[test]
fn a_watched_folders_parents_can_still_be_renamed() {
    let (c, cookie) = core();
    let b = folder(&c, "a").join("b");
    fs::create_dir(&b).unwrap();
    let lease = lease_of(&subscribe(&c, &cookie, &[&b], None));
    fs::rename(c.home().join("a"), c.home().join("a2")).unwrap();
    fs::write(c.home().join("a2").join("b").join("x.md"), "x").unwrap();
    subscribe(&c, &cookie, &[&b], Some(&lease));
}

/// `None` when the volume makes no 8.3 names.
#[cfg(windows)]
fn short_path(path: &Path) -> Option<PathBuf> {
    use std::os::windows::process::CommandExt;
    let out = std::process::Command::new("cmd")
        .raw_arg(format!(
            r#"/c for %I in ("{}") do @echo %~sI"#,
            path.display()
        ))
        .output()
        .unwrap();
    let short = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
    (out.status.success() && short != path && short.exists()).then_some(short)
}

#[cfg(windows)]
#[test]
fn a_change_made_through_a_short_name_is_heard() {
    let (c, cookie) = core();
    let d = folder(&c, "a folder with a long name");
    let Some(short) = short_path(&d) else {
        eprintln!("skipped: no 8.3 name for {}", d.display());
        return;
    };
    subscribe(&c, &cookie, &[&d], None);
    let mut socket = events(&c);
    fs::write(short.join("new.md"), "x").unwrap();
    changed(&mut socket, &shown(&c, &d));
}
