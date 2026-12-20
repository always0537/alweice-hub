//! `POST /api/files/watch` (PRD-37 I16) over real HTTP, with the real file watcher: who may
//! subscribe, what it answers, the `files.changed` events on the event socket, and how many
//! folders the system watches (`TestCore::watched_dirs`).
//!
//! A change may come as several events (creating and writing a file can fall in two debounce
//! batches), and on Windows a first-level folder is watched with everything under it: the tests
//! wait for one event naming the path and never count events.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::machines::{connect_to, eventually};
use common::{JSON, Resp, Socket, TestCore, next, sign_in, try_connect};
use serde_json::{Value, json};

const VIA: (&str, &str) = ("X-Alweice-Via", "browser");
const WATCH: &str = "/api/files/watch";

/// A core with a password, and the cookie of a browser signed in to it.
fn core() -> (TestCore, String) {
    let c = TestCore::start(&[]);
    c.set_password(common::live::PASSWORD);
    let cookie = sign_in(&c);
    (c, cookie)
}

/// A new folder `name` in the core's home folder.
fn folder(c: &TestCore, name: &str) -> PathBuf {
    let dir = c.home().join(name);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// `path` as the core spells it.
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

/// Subscribes `paths` for `lease`; the answer, which must be a 200.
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

/// The event socket, from the messages sent after now.
fn events(c: &TestCore) -> Socket {
    let since = c.sessions().seq();
    try_connect(
        c,
        &format!("since={since}"),
        &[("Authorization", &c.bearer())],
    )
    .unwrap_or_else(|e| panic!("{e:?}"))
}

/// The first `files.changed` whose paths hold `path`, within 20 seconds. The socket's own read
/// timeout is not enough: pings and other events keep it from running out.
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
fn a_subscription_answers_its_lease_and_the_paths_it_watches() {
    let (c, cookie) = core();
    let d = folder(&c, "proj");
    let f = d.join("report.md");
    fs::write(&f, "x").unwrap();
    let answer = subscribe(&c, &cookie, &[&d, &f], None);
    assert!(!lease_of(&answer).is_empty(), "{answer}");
    assert_eq!(answer["watching"], json!([shown(&c, &d), shown(&c, &f)]));
    assert_eq!(answer["fallback"], json!([]));
}

#[test]
fn a_known_lease_is_kept_and_an_unknown_one_replaced() {
    let (c, cookie) = core();
    let d = folder(&c, "proj");
    let lease = lease_of(&subscribe(&c, &cookie, &[&d], None));
    assert_eq!(
        lease_of(&subscribe(&c, &cookie, &[&d], Some(&lease))),
        lease
    );
    let other = lease_of(&subscribe(&c, &cookie, &[&d], Some("nope")));
    assert!(!other.is_empty());
    assert_ne!(other, "nope");
}

#[test]
fn a_wrong_body_is_a_bad_request() {
    let (c, cookie) = core();
    let many: Vec<String> = (0..501).map(|i| format!("/p{i}")).collect();
    let bodies = [
        json!({ "paths": many }).to_string(),
        json!({ "paths": "/x" }).to_string(),
        json!({ "paths": [1] }).to_string(),
        json!({}).to_string(),
        json!({ "paths": [], "lease": 5 }).to_string(),
        json!({ "paths": [], "lease": null }).to_string(),
        "[]".to_string(),
        "nope".to_string(),
    ];
    for body in bodies {
        let r = post(&c, &[("Cookie", &cookie)], &body);
        assert_eq!(r.status, 400, "{body}: {}", r.body);
        assert_eq!(r.code(), "BAD_REQUEST", "{body}");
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
fn many_files_written_at_once_are_heard() {
    let (c, cookie) = core();
    let d = folder(&c, "proj");
    subscribe(&c, &cookie, &[&d], None);
    let mut socket = events(&c);
    for i in 0..5 {
        fs::write(d.join(format!("f{i}.md")), "x").unwrap();
    }
    changed(&mut socket, &shown(&c, &d));
}

#[test]
fn a_folder_two_leases_want_is_watched_once() {
    let (c, cookie) = core();
    let d = folder(&c, "proj");
    let a = lease_of(&subscribe(&c, &cookie, &[&d], None));
    let b = lease_of(&subscribe(&c, &cookie, &[&d.join("x.md")], None));
    assert_eq!(c.watched_dirs(), 1);
    subscribe(&c, &cookie, &[], Some(&a));
    assert_eq!(c.watched_dirs(), 1);
    subscribe(&c, &cookie, &[], Some(&b));
    assert_eq!(c.watched_dirs(), 0);
}

#[test]
fn a_lease_not_renewed_for_a_minute_lets_its_folders_go() {
    let (mut c, _) = core();
    c.watch_sweep = Some(Duration::from_millis(100));
    c.restart();
    let cookie = sign_in(&c);
    let d = folder(&c, "proj");
    subscribe(&c, &cookie, &[&d], None);
    c.clock.advance(61);
    eventually(Duration::from_secs(2), "the lease expired", || {
        c.watched_dirs() == 0
    });

    // `e` is never renewed: once it is gone, the sweep has seen the renewed lease too.
    let e = folder(&c, "e");
    let renewed = lease_of(&subscribe(&c, &cookie, &[&d], None));
    subscribe(&c, &cookie, &[&e], None);
    c.clock.advance(30);
    subscribe(&c, &cookie, &[&d], Some(&renewed));
    c.clock.advance(31);
    eventually(
        Duration::from_secs(2),
        "only the renewed lease is left",
        || c.watched_dirs() == 1,
    );
}

#[test]
fn a_new_list_for_a_lease_replaces_its_old_one() {
    let (c, cookie) = core();
    let d1 = folder(&c, "d1");
    let d2 = folder(&c, "d2");
    let lease = lease_of(&subscribe(&c, &cookie, &[&d1], None));
    let answer = subscribe(&c, &cookie, &[&d2], Some(&lease));
    assert_eq!(answer["watching"], json!([shown(&c, &d2)]));
    assert_eq!(c.watched_dirs(), 1);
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

/// On Windows the first-level folder of such a path exists and is watched (ADR-37-6).
#[cfg(unix)]
#[test]
fn a_path_under_a_missing_folder_falls_back_to_polling() {
    let (c, cookie) = core();
    let nowhere = c.home().join("no").join("such").join("x");
    let answer = subscribe(&c, &cookie, &[&nowhere], None);
    assert_eq!(answer["watching"], json!([]));
    assert_eq!(answer["fallback"], json!([shown(&c, &nowhere)]));
}

#[test]
fn a_remote_machines_lease_is_kept_by_the_remote() {
    let (a, cookie) = core();
    let b = TestCore::start(&[]);
    connect_to(&a, "m1", &b);
    let body = json!({ "paths": [b.home()] }).to_string();
    let path = format!("/api/machines/m1{WATCH}");
    let r = a.req("POST", &path, &[("Cookie", &cookie), JSON], Some(&body));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(b.watched_dirs(), 1);
    assert_eq!(a.watched_dirs(), 0);
    let bearer = a.bearer();
    let r = a.req(
        "POST",
        &path,
        &[("Authorization", &bearer), JSON],
        Some(&body),
    );
    assert_eq!(r.status, 403, "{}", r.body);
    assert_eq!(r.code(), "BROWSER_ONLY");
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

#[cfg(windows)]
#[test]
fn only_changes_of_a_watched_path_are_reported() {
    let (c, cookie) = core();
    let d = folder(&c, "d");
    let e = folder(&c, "e");
    let deep = d.join("sub").join("deep");
    fs::create_dir_all(&deep).unwrap();
    subscribe(&c, &cookie, &[&d], None);
    let mut socket = events(&c);
    fs::write(e.join("x.md"), "x").unwrap();
    fs::write(deep.join("x.md"), "x").unwrap();
    fs::write(d.join("x.md"), "x").unwrap();
    let message = changed(&mut socket, &shown(&c, &d));
    let paths = message["data"]["paths"].as_array().unwrap();
    assert!(!paths.iter().any(|p| *p == shown(&c, &e)), "{message}");
}

#[cfg(windows)]
#[test]
fn a_path_through_a_junction_changes_with_its_target() {
    let (c, cookie) = core();
    let target = folder(&c, "target");
    fs::create_dir(target.join("sub")).unwrap();
    let link = c.home().join("link");
    let made = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(&link)
        .arg(&target)
        .output()
        .unwrap();
    if !made.status.success() {
        // The comparison through the junction is still checked by the unit tests of
        // `files::watch` (`a_junction_is_compared_by_where_it_leads`).
        eprintln!(
            "skipped: mklink /J failed ({}): {}",
            made.status,
            String::from_utf8_lossy(&made.stderr)
        );
        return;
    }
    let sub = link.join("sub");
    subscribe(&c, &cookie, &[&sub], None);
    let mut socket = events(&c);
    fs::write(target.join("sub").join("x.md"), "x").unwrap();
    changed(&mut socket, &shown(&c, &sub));
}

/// The 8.3 short spelling of `path`, from cmd; `None` when the volume makes none.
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
