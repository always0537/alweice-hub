//! The whole server put together: every part's routes are there, behind the sign-in and the body
//! limits. Every Rust change runs these, so only short flows belong here.

mod common;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use common::live::{PASSWORD, assert_error};
use common::{JSON, TestCore, next, origin, sign_in, try_connect};
use hub_base::testing::{browser, wait_until, with_token};
use hub_platform::dir_key;
use serde_json::json;

/// One route of each part.
const PARTS: &[(&str, &str)] = &[
    ("files", "/api/files/roots"),
    ("agents", "/api/agents"),
    ("plugins", "/api/plugins/jobs"),
    ("services", "/api/services"),
    ("sessions", "/api/sessions"),
    ("machines", "/api/machines"),
    ("transfers", "/api/transfers"),
    ("terminals", "/api/terminals"),
];

/// The body limit registered for every path in `registered_limits_answer_413`.
const REGISTERED: usize = 1024 * 1024;

/// A core with a password, and the cookie of a signed-in browser.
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

/// A path of no part is a 404 with the token too.
#[test]
fn the_services_part_is_wired() {
    let (c, cookie) = core();
    let path = "/api/services/jira/sign-in";
    let r = with_token(&c, "DELETE", path, None);
    let message = "This is only for a signed-in browser.";
    assert_error(&r, 403, "BROWSER_ONLY", message);
    let r = browser(&c, &cookie, "DELETE", path, None);
    assert_eq!(r.status, 204, "{}", r.body);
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
    assert!(features.contains(&json!("git-changes")), "{features:?}");
}

#[test]
fn the_services_are_offered() {
    let (c, cookie) = core();
    let services = || {
        let r = browser(&c, &cookie, "GET", "/api/services", None);
        assert_eq!(r.status, 200, "{}", r.body);
        r.json()["services"].take()
    };
    let before = services();
    let offered = before.as_array().unwrap().iter();
    let offered: Vec<_> = offered
        .map(|s| (s["id"].clone(), s["state"].clone()))
        .collect();
    let off = json!("off");
    assert_eq!(
        offered,
        ["jira", "bitbucket", "slack"].map(|id| (json!(id), off.clone()))
    );
    assert!(before[0]["signInHint"].is_null() && before[1]["signInHint"].is_string());
    assert!(before[0]["app"].is_null() && before[1]["app"].is_null());
    assert!(before[2]["app"]["hint"].is_string() && before[2]["app"]["clientId"].is_null());
    let r = browser(&c, &cookie, "POST", "/api/services/refresh", Some("{}"));
    assert_eq!(r.status, 202, "{}", r.body);
    assert_eq!(services(), before);

    let r = with_token(&c, "GET", "/api/hub", None);
    let features = r.json()["features"].take();
    let features = features.as_array().unwrap();
    assert!(features.contains(&json!("service-tools")), "{features:?}");
}

#[test]
fn registered_limits_answer_413() {
    let (c, cookie) = core();
    let (bearer, origin) = (c.bearer(), origin(&c));
    let token = [("Authorization", bearer.as_str()), JSON];
    let page = [("Cookie", cookie.as_str()), ("Origin", &origin), JSON];
    let over = (REGISTERED + 1).to_string();
    // More than the default limit: without its registration a path refuses this too.
    let between = json!({ "text": "a".repeat(100 * 1024) }).to_string();
    for (method, path, headers) in [
        ("POST", "/mcp", &token[..]),
        ("PUT", "/api/agents/x/prompt", &page),
        ("POST", "/api/sessions/x/mail", &token),
        ("PUT", "/api/sessions/x/team/lead", &token),
        ("POST", "/api/team-sessions", &token),
        ("POST", "/api/hub-requests/x", &token),
        ("PUT", "/api/service-tools/x", &token),
    ] {
        // Only declared: the core refuses it before it reads the body.
        let declared = [headers, &[("Content-Length", &over)]].concat();
        let r = c.req(method, path, &declared, None);
        assert_eq!(r.status, 413, "{method} {path}: {}", r.body);
        assert_error(&r, 413, "PAYLOAD_TOO_LARGE", "Request too large.");

        let r = c.req(method, path, headers, Some(&between));
        assert_ne!(r.status, 413, "{method} {path}, 100 KiB: {}", r.body);
    }
}

#[test]
fn unknown_paths_are_json_404() {
    let (c, cookie) = core();
    for path in ["/api/nope", "/api/agents/x/nope"] {
        let r = browser(&c, &cookie, "GET", path, None);
        assert_error(&r, 404, "NOT_FOUND", "Not found.");
    }
}

#[test]
fn the_event_socket_starts() {
    let (c, cookie) = core();
    let headers = [("Cookie", cookie.as_str()), ("Origin", &origin(&c))];
    let mut socket = try_connect(&c, "since=0", &headers).unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(next(&mut socket)["type"], "hello");
}

/// Its background task turns what the system says into `files.changed`.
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
    // Pings keep the socket's own read timeout from running out.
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
fn a_folder_nobody_follows_is_forgotten_at_the_start() {
    let (mut c, _) = core();
    let add = "INSERT INTO folders (cwd_key, kind) VALUES ('left', 'plain')";
    c.db().execute(add, []).unwrap();
    c.restart();
    let count = "SELECT COUNT(*) FROM folders";
    let left: i64 = c.db().query_row(count, [], |r| r.get(0)).unwrap();
    assert_eq!(left, 0);
}

#[test]
fn remote_previews_go_through_the_machines() {
    let (mut c, _) = core();
    // Nothing listens there, so it stays offline.
    c.db()
        .execute(
            "INSERT INTO machines (id, name, target, host_key_alias, dedupe_key, os, created_at)
             VALUES ('m1', 'box', 'wc@127.0.0.1:1', 'alweice-m1', 'hub-m1', 'linux', 1)",
            [],
        )
        .unwrap();
    // The machines are read at the start, when every browser is locked.
    c.restart();
    let cookie = sign_in(&c);
    let body = json!({ "machine": "m1", "path": "/x" }).to_string();
    let r = browser(&c, &cookie, "POST", "/api/files/view-token", Some(&body));
    let message = "This machine is offline. Reconnect it first.";
    assert_error(&r, 503, "MACHINE_OFFLINE", message);
}

/// It tries to connect each machine, and takes over the result of the update before it. Nothing asks
/// it to.
#[test]
fn the_machines_part_starts_its_work() {
    let (mut c, _) = core();
    // Nothing listens there.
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
        // A machine never tried is offline too, but without a reason.
        if machine["state"] == "offline" && !machine["reason"].is_null() {
            break;
        }
        assert!(Instant::now() < deadline, "not tried: {machine}");
        std::thread::sleep(Duration::from_millis(50));
    }
    // Answered only once that is done.
    let r = with_token(&c, "GET", "/api/hub/update", None);
    assert_eq!((r.status, r.body.as_str()), (200, "null"));
}

/// It goes on with the transfer the core before it left running, which then waits for its machine, and
/// drops the one that ended long ago. Nothing asks it to.
#[test]
fn the_transfers_part_starts_its_work() {
    let (mut c, _) = core();
    // Nothing listens there.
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

/// The answer is that of the sessions, which take the agent off the list.
#[test]
fn removing_an_agent_goes_through_the_other_parts() {
    let (c, cookie) = core();
    let r = browser(&c, &cookie, "DELETE", "/api/agents/nope", None);
    assert_error(&r, 404, "NOT_FOUND", "Agent not found.");
}

/// An agent and its session `s1`, which works in the folder it returns, once the core is started
/// again.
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

/// Which agent and folder it is about, only the sessions know.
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

/// Its background task looks at what the Hub left in the projects, and finds here that it cannot
/// read a file. Nothing asks it to.
#[test]
fn the_plugins_part_starts_its_work() {
    let (mut c, _) = core();
    let dir = add_session(&c);
    let file = ".claude/settings.local.json";
    std::fs::create_dir(dir.join(".claude")).unwrap();
    std::fs::write(dir.join(file), "{ // mine\n}").unwrap();
    let written = json!({ "plugins": ["jira"], "files": { file: false } }).to_string();
    let row = (dir_key(&dir), dir.to_string_lossy(), written);
    c.db()
        .execute(
            "INSERT INTO project_files (kind, project_key, root, written)
             VALUES ('claude', ?1, ?2, ?3)",
            row,
        )
        .unwrap();
    c.restart();
    let cookie = sign_in(&c);
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let r = browser(&c, &cookie, "GET", "/api/plugins/hub", None);
        assert_eq!(r.status, 200, "{}", r.body);
        if r.json()["projects"][0]["problems"] == json!({ "claude": ["unreadable"] }) {
            break;
        }
        assert!(Instant::now() < deadline, "no problem found: {}", r.body);
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Its background task looks at the folders of the sessions, and tells that one is gone. Nothing
/// asks it to.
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
    // Pings keep the socket's own read timeout from running out.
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

/// What is set for the project, only the plugins know.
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

/// Whether there is such a session, only the sessions know.
#[test]
fn mail_reaches_the_sessions() {
    let c = TestCore::start(&[]);
    let body = json!({
        "id": "01JF9Q0000000000000000000A",
        "from": { "session": "s2", "title": "x", "agent": "A", "machine": "box" },
        "text": "hi",
    })
    .to_string();
    let bearer = c.bearer();
    let headers = [("Authorization", bearer.as_str()), JSON];
    let r = c.req("POST", "/api/sessions/nope/mail", &headers, Some(&body));
    assert_error(&r, 404, "SESSION_NOT_FOUND", "Session not found.");
}

/// The sessions' endpoint for the agents has the tools of the messages.
#[test]
fn agents_get_the_message_tools() {
    let c = TestCore::start(&[]);
    let ticket = common::launch(&c, "s1", &c.data_dir());
    let auth = format!("Bearer {}", ticket.key);
    let list = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }).to_string();
    let headers = [("Authorization", auth.as_str()), JSON];
    let r = c.req("POST", "/mcp", &headers, Some(&list));
    assert_eq!(r.status, 200, "{}", r.body);
    let answer = r.json();
    let tools = answer["result"]["tools"].as_array().unwrap();
    for name in ["list_sessions", "send_message"] {
        assert!(tools.iter().any(|tool| tool["name"] == name), "{answer}");
    }
}

/// The notifier puts them there.
#[cfg(feature = "test-hooks")]
#[test]
fn session_notices_reach_the_bus() {
    use common::live::{add_agent, core, create, live, on_prompt, request, write_script};
    use common::quota::until;

    let c = core();
    let agent = add_agent(&c, None, "A");
    let mut socket = try_connect(&c, "since=0", &[("Authorization", &c.bearer())])
        .unwrap_or_else(|e| panic!("{e:?}"));
    write_script(&c, live(json!({}), on_prompt(json!([request("r1")]))));
    let session = create(&c, &agent, "hi");
    let events = until(&mut socket, |event| event["type"] == "session.notice");
    let notice = events.last().unwrap();
    assert_eq!(notice["session"], session["id"], "{notice}");
    assert_eq!(notice["data"]["kind"], "needs_you", "{notice}");
}
