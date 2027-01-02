mod common;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use common::live::{PASSWORD, assert_error};
use common::{TestCore, next, origin, sign_in, try_connect};
use hub_base::testing::{browser, wait_until, with_token};
use hub_platform::dir_key;
use serde_json::json;

const PARTS: &[(&str, &str)] = &[
    ("files", "/api/files/roots"),
    ("agents", "/api/agents"),
    ("plugins", "/api/plugins/jobs"),
    ("services", "/api/services"),
    ("pulls", "/api/pulls"),
    ("schedules", "/api/schedules"),
    ("sessions", "/api/sessions"),
    ("machines", "/api/machines"),
    ("transfers", "/api/transfers"),
    ("terminals", "/api/terminals"),
    ("licenses", "/api/licenses"),
];

fn core() -> (TestCore, String) {
    let c = TestCore::start(&[]);
    c.set_password(PASSWORD);
    let cookie = sign_in(&c);
    (c, cookie)
}

#[test]
fn every_part_is_wired() {
    let (c, cookie) = core();
    for (part, path) in PARTS {
        let r = browser(&c, &cookie, "GET", path, None);
        assert_eq!(r.status, 200, "{part}: GET {path}: {}", r.body);
    }
}

#[test]
fn every_part_needs_sign_in() {
    let (c, _) = core();
    for (part, path) in PARTS {
        let r = c.get(path);
        assert_eq!(r.status, 401, "{part}: GET {path}: {}", r.body);
        assert_error(&r, 401, "UNAUTHORIZED", "Sign in first.");
    }
}

#[test]
fn the_folders_part_is_wired() {
    let (c, cookie) = core();
    let r = browser(&c, &cookie, "GET", "/api/git/changes", None);
    assert_error(&r, 400, "BAD_REQUEST", "Bad query.");
    let r = browser(&c, &cookie, "GET", "/api/git/diff", None);
    assert_error(&r, 400, "BAD_REQUEST", "Bad query.");
    let r = browser(&c, &cookie, "POST", "/api/git/fetch", Some("{}"));
    assert_error(&r, 400, "BAD_REQUEST", "\"folder\" must be a string.");

    let r = with_token(&c, "GET", "/api/hub", None);
    let features = r.json()["features"].take();
    let features = features.as_array().unwrap();
    for feature in ["git-changes", "session-teams", "schedules", "terminals"] {
        assert!(features.contains(&json!(feature)), "{features:?}");
    }
}

#[test]
fn the_files_part_starts_its_work() {
    let (c, cookie) = core();
    let headers = [("Cookie", cookie.as_str()), ("Origin", &origin(&c))];
    let mut socket = try_connect(&c, "since=0", &headers).unwrap_or_else(|e| panic!("{e:?}"));
    let dir = c.home().join("proj");
    std::fs::create_dir(&dir).unwrap();
    let body = json!({ "paths": [dir] }).to_string();
    let r = browser(&c, &cookie, "POST", "/api/files/watch", Some(&body));
    assert_eq!(r.status, 200, "{}", r.body);
    let watched = &r.json()["watching"][0];
    assert!(watched.is_string(), "{}", r.body);

    std::fs::write(dir.join("a.txt"), "x").unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        assert!(Instant::now() < deadline, "no files.changed");
        let event = next(&mut socket);
        let paths = event["data"]["paths"].as_array();
        if event["type"] == "files.changed" && paths.is_some_and(|p| p.contains(watched)) {
            break;
        }
    }
}

#[test]
fn remote_previews_go_through_the_machines() {
    let (mut c, _) = core();
    c.db()
        .execute(
            "INSERT INTO machines (id, name, target, host_key_alias, dedupe_key, os, created_at)
             VALUES ('m1', 'box', 'wc@127.0.0.1:1', 'alweice-m1', 'hub-m1', 'linux', 1)",
            [],
        )
        .unwrap();
    c.restart();
    let cookie = sign_in(&c);
    let body = json!({ "machine": "m1", "path": "/x" }).to_string();
    let r = browser(&c, &cookie, "POST", "/api/files/view-token", Some(&body));
    let message = "This machine is offline. Reconnect it first.";
    assert_error(&r, 503, "MACHINE_OFFLINE", message);
}

#[test]
fn the_machines_part_starts_its_work() {
    let (mut c, _) = core();
    c.db()
        .execute(
            "INSERT INTO machines (id, name, target, host_key_alias, dedupe_key, os, created_at)
             VALUES ('m1', 'box', 'wc@127.0.0.1:1', 'alweice-m1', 'hub-m1', 'linux', 1)",
            [],
        )
        .unwrap();
    c.restart();
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let r = with_token(&c, "GET", "/api/machines", None);
        assert_eq!(r.status, 200, "{}", r.body);
        let list = r.json();
        let machine = &list["machines"][0];
        if machine["state"] == "offline" && !machine["reason"].is_null() {
            break;
        }
        assert!(Instant::now() < deadline, "not tried: {machine}");
        std::thread::sleep(Duration::from_millis(50));
    }
    let r = with_token(&c, "GET", "/api/hub/update", None);
    assert_eq!((r.status, r.body.as_str()), (200, "null"));
}

#[test]
fn the_transfers_part_starts_its_work() {
    let (mut c, _) = core();
    c.db()
        .execute_batch(
            "INSERT INTO machines (id, name, target, host_key_alias, dedupe_key, os, created_at)
             VALUES ('m1', 'box', 'wc@127.0.0.1:1', 'alweice-m1', 'hub-m1', 'linux', 1);
             INSERT INTO transfers (id, op, from_machine, to_machine, dest, name, count, state,
                                    files, done_files, bytes, done_bytes, failed, seq, at, ended)
             VALUES ('01JF000000000000000000000A', 'copy', 'm1', 'local', '/in', 'a', 1, 'running', 1, 0, 1, 0, 0, 1, 1, NULL),
                    ('01JF0000000000000000000000', 'copy', 'm1', 'local', '/in', 'b', 1, 'done', 1, 1, 1, 1, 0, 0, 1, 1);
             INSERT INTO transfer_items (transfer, seq, top, rel, kind, size, dest_rel, answer, state)
             VALUES ('01JF000000000000000000000A', 0, '/a', '', 'file', 1, 'a', 'fail', 'todo');",
        )
        .unwrap();
    c.restart();
    let cookie = sign_in(&c);
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let r = browser(&c, &cookie, "GET", "/api/transfers", None);
        assert_eq!(r.status, 200, "{}", r.body);
        let list = r.json();
        let transfers = list["transfers"].as_array().unwrap();
        if transfers.len() == 1 && transfers[0]["state"] == "waiting" {
            assert_eq!(transfers[0]["id"], "01JF000000000000000000000A", "{list}");
            assert_eq!(transfers[0]["wait"]["machine"], "m1", "{list}");
            break;
        }
        assert!(Instant::now() < deadline, "not taken over: {list}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn the_terminals_part_starts_its_work() {
    let (mut c, _) = core();
    let add = "INSERT INTO terminals (id, name, shell, cwd, created_at)
               VALUES ('t1', 'dev', 'cmd', ?1, 1)";
    c.db().execute(add, [c.home().to_string_lossy()]).unwrap();
    c.restart();
    let cookie = sign_in(&c);
    let r = browser(&c, &cookie, "GET", "/api/terminals", None);
    let list = r.json();
    let terminal = &list["terminals"][0];
    assert_eq!(terminal["name"], "dev", "{list}");
    assert_eq!(terminal["endReason"], "hub-stopped", "{list}");
}

fn add_session(c: &TestCore) -> PathBuf {
    let dir = c.home().join("proj");
    std::fs::create_dir(&dir).unwrap();
    let db = c.db();
    db.execute(
        "INSERT INTO agents (id, kind, dir, dir_key, name, name_key)
         VALUES ('a1', 'claude', NULL, '', 'A', 'a')",
        [],
    )
    .unwrap();
    db.execute(
        "INSERT INTO sessions (id, agent_id, agent_session_id, cwd, title, updated_at)
         VALUES ('s1', 'a1', 'x1', ?1, 'x', 1)",
        [dir.to_string_lossy()],
    )
    .unwrap();
    dir
}

#[test]
fn plugin_lookups_of_a_session_go_through_the_sessions() {
    let (mut c, _) = core();
    let dir = add_session(&c);
    c.restart();
    let cookie = sign_in(&c);
    let r = browser(&c, &cookie, "GET", "/api/plugins/sessions/s1", None);
    assert_eq!(r.status, 200, "{}", r.body);
    let view = r.json();
    assert_eq!(view["project"]["root"], json!(dir), "{view}");
    assert_eq!(view["agent"]["id"], "a1", "{view}");
}

#[test]
fn the_sessions_part_starts_its_work() {
    let (mut c, _) = core();
    let dir = add_session(&c);
    c.restart();
    let cookie = sign_in(&c);
    let headers = [("Cookie", cookie.as_str()), ("Origin", &origin(&c))];
    let mut socket = try_connect(&c, "since=0", &headers).unwrap_or_else(|e| panic!("{e:?}"));
    // Windows keeps a folder while a process works in it, as the git the core runs there does.
    wait_until("the folder to go", || std::fs::remove_dir(&dir).is_ok());
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        assert!(Instant::now() < deadline, "no session.patch of the folder");
        let event = next(&mut socket);
        if event["type"] == "session.patch" && event["data"]["folder"]["missing"] == true {
            assert_eq!(event["session"], "s1", "{event}");
            break;
        }
    }
}

#[cfg(feature = "test-hooks")]
#[test]
fn a_launch_gets_its_project_plugins() {
    use common::live::{add_agent, calls, core, create, work};

    let c = core();
    let agent = add_agent(&c, None, "A");
    c.db()
        .execute(
            "INSERT INTO project_switches (kind, project_key, plugin, is_on)
             VALUES ('claude', ?1, 'jira', 0)",
            [dir_key(&work(&c))],
        )
        .unwrap();
    create(&c, &agent, "hi");
    let calls = calls(&c);
    let start = calls.iter().find(|call| call["call"] == "start").unwrap();
    assert_eq!(
        start["plugins"]["switches"],
        json!({ "jira": false }),
        "{start}"
    );
}

#[cfg(feature = "test-hooks")]
#[test]
fn the_teams_part_is_wired() {
    let (c, _) = core();
    let cookie = sign_in(&c);
    let nobody = json!({ "machine": "local", "id": "nope" });
    let body = json!({ "session": nobody, "to": null }).to_string();
    let r = browser(&c, &cookie, "POST", "/api/teams/move", Some(&body));
    assert_error(&r, 404, "SESSION_NOT_FOUND", "Session not found.");
}
