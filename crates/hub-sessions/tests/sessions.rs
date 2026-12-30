//! `/api/sessions*` and `/api/agents/{id}/existing-sessions` over real HTTP, with the CLI's
//! token. Every agent's sessions are read through the script driver (`HUB_TEST_SESSION_SCRIPT`,
//! here `Hooks::session_script`), never through a real CLI.

#![cfg(feature = "testing")]

mod common;

use std::fs;
use std::path::PathBuf;

use common::{JSON, Resp, START, TestCore};
use hub_platform::testing::write_fake_cli;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const PASSWORD: &str = "pw-Kq7!zR2w";

const S1: &str = "8f1c2a4e-0000-4000-8000-000000000001";
const S2: &str = "8f1c2a4e-0000-4000-8000-000000000002";
const S3: &str = "8f1c2a4e-0000-4000-8000-000000000003";
const S4: &str = "8f1c2a4e-0000-4000-8000-000000000004";

/// A core with a password, a signed-in `~/.claude` (an empty `.credentials.json`), a
/// signed-out `~/.claude-off`, a `claude` CLI, a `work` folder, and the script driver reading
/// `script.json` (holding [`script`]).
fn core() -> TestCore {
    let mut c = common::start();
    c.set_password(PASSWORD);
    sign_in(&c, ".claude");
    fs::create_dir(c.home().join(".claude-off")).unwrap();
    write_fake_cli(&c.bin(), "claude", "1.0 (Claude Code)").unwrap();
    fs::create_dir(work(&c)).unwrap();
    write_script(&c, &script());
    c.hooks_mut().session_script = Some(script_path(&c));
    c.restart();
    c
}

/// Makes `~/<folder>` a signed-in Claude Code folder.
fn sign_in(c: &TestCore, folder: &str) {
    let dir = c.home().join(folder);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(".credentials.json"), "").unwrap();
}

fn script_path(c: &TestCore) -> PathBuf {
    c.dir.path().join("script.json")
}

fn write_script(c: &TestCore, script: &Value) {
    fs::write(script_path(c), script.to_string()).unwrap();
}

fn script_hash(c: &TestCore) -> Vec<u8> {
    Sha256::digest(fs::read(script_path(c)).unwrap()).to_vec()
}

/// Four sessions in any folder (S3 without a time), and S1's history.
fn script() -> Value {
    json!({
        "existing": [
            {"agentSessionId": S1, "title": "First", "updatedAt": START + 10},
            {"agentSessionId": S2, "title": "Second", "updatedAt": START + 30},
            {"agentSessionId": S3, "title": "Third", "updatedAt": null},
            {"agentSessionId": S4, "title": "Fourth", "updatedAt": START + 20},
        ],
        "history": {
            S1: {
                "items": [{"type": "user", "text": "hi"}, {"type": "assistant", "text": "hello"}],
                "title": "First, renamed",
                "updatedAt": START + 100,
            },
        },
    })
}

fn work(c: &TestCore) -> PathBuf {
    c.dir.path().join("work")
}

fn work_text(c: &TestCore) -> String {
    work(c).display().to_string()
}

fn get(c: &TestCore, path: &str) -> Resp {
    c.req("GET", path, &[("Authorization", &c.bearer())], None)
}

fn send(c: &TestCore, method: &str, path: &str, body: Option<&str>) -> Resp {
    c.req(method, path, &[("Authorization", &c.bearer()), JSON], body)
}

fn assert_error(r: &Resp, status: u16, code: &str, message: &str) {
    assert_eq!(r.status, status, "{}", r.body);
    assert_eq!(r.code(), code, "{}", r.body);
    assert_eq!(r.json()["error"]["message"], message, "{}", r.body);
    assert_eq!(
        r.header("content-type"),
        Some("application/json"),
        "{}",
        r.body
    );
}

/// Adds a Claude Code agent; `dir: None` is `~/.claude`. Returns its id.
fn add_agent(c: &TestCore, dir: Option<&str>, name: &str) -> String {
    let body = json!({ "kind": "claude", "dir": dir, "name": name }).to_string();
    let r = send(c, "POST", "/api/agents", Some(&body));
    assert_eq!(r.status, 201, "{}", r.body);
    r.json()["id"].as_str().unwrap().to_string()
}

/// Every byte but letters and digits percent-encoded, for a query value.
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

fn existing_path(agent_id: &str, cwd: &str) -> String {
    format!(
        "/api/agents/{agent_id}/existing-sessions?cwd={}",
        encode(cwd)
    )
}

/// The `agentSessionId`s of a `{"sessions": [...]}` answer, in order.
fn session_ids(r: &Resp) -> Vec<String> {
    r.json()["sessions"]
        .as_array()
        .unwrap_or_else(|| panic!("{}", r.body))
        .iter()
        .map(|s| s["agentSessionId"].as_str().unwrap().to_string())
        .collect()
}

fn import_body(agent_id: &str, agent_session_id: &str, cwd: &str) -> String {
    json!({ "agentId": agent_id, "agentSessionId": agent_session_id, "cwd": cwd }).to_string()
}

fn import(c: &TestCore, agent_id: &str, agent_session_id: &str) -> Resp {
    let body = import_body(agent_id, agent_session_id, &work_text(c));
    send(c, "POST", "/api/sessions/import", Some(&body))
}

/// Imports a session from the work folder and returns it.
fn imported(c: &TestCore, agent_id: &str, agent_session_id: &str) -> Value {
    let r = import(c, agent_id, agent_session_id);
    assert_eq!(r.status, 201, "{}", r.body);
    r.json()
}

fn list(c: &TestCore) -> Vec<Value> {
    let r = get(c, "/api/sessions");
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["sessions"].as_array().unwrap().clone()
}

/// `v` without the sessions' `folder`: a session, a list of them, or an answer holding one
/// in `session`. The core asks git about the work folder in the background, so `folder` may
/// change between two reads (`tests/folders.rs` tests it).
fn without_folder(v: impl Into<Value>) -> Value {
    let mut v = v.into();
    match &mut v {
        Value::Array(items) => {
            for item in items {
                *item = without_folder(item.take());
            }
        }
        Value::Object(map) => {
            map.remove("folder");
            if let Some(session) = map.get_mut("session") {
                *session = without_folder(session.take());
            }
        }
        _ => {}
    }
    v
}

fn keys(v: &Value) -> Vec<&str> {
    let mut keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort_unstable();
    keys
}

#[test]
fn script_hook_replaces_the_drivers() {
    let mut c = core();
    let agent = add_agent(&c, None, "Work");
    let r = get(&c, &existing_path(&agent, &work_text(&c)));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(session_ids(&r), [S2, S4, S1, S3]);

    // Without a script the agent's own adapter answers, whatever it finds.
    c.hooks_mut().session_script = None;
    c.restart();
    let r = get(&c, &existing_path(&agent, &work_text(&c)));
    for id in [S1, S2, S3, S4] {
        assert!(!r.body.contains(id), "{}", r.body);
    }
}

#[test]
fn list_sessions() {
    let c = core();
    let r = get(&c, "/api/sessions");
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["sessions"], json!([]));

    let agent = add_agent(&c, None, "Work");
    let first = imported(&c, &agent, S1);
    let second = imported(&c, &agent, S2);
    let sessions = list(&c);
    assert_eq!(
        without_folder(sessions.clone()),
        without_folder(vec![second.clone(), first.clone()])
    );
    for s in &sessions {
        assert_eq!(
            keys(s),
            [
                "agentHint",
                "agentId",
                "agentName",
                "agentSessionId",
                "agentStatus",
                "asks",
                "attention",
                "background",
                "cwd",
                "exitReason",
                "folder",
                "id",
                "kindName",
                "lastSentAt",
                "lead",
                "owner",
                "pinnedAt",
                "report",
                "resumable",
                "state",
                "team",
                "title",
                "turnRunning",
                "unread",
                "updatedAt"
            ]
        );
        assert_eq!(s["agentId"], agent.as_str());
        assert_eq!(s["agentName"], "Work");
        assert_eq!(s["kindName"], "Claude Code");
    }
    assert_eq!(second["agentSessionId"], S2);
    assert_eq!(second["updatedAt"], START + 30);
    assert_eq!(first["updatedAt"], START + 10);
}

#[test]
fn sessions_survive_a_restart() {
    let mut c = core();
    let agent = add_agent(&c, None, "Work");
    imported(&c, &agent, S1);
    imported(&c, &agent, S4);
    let before = list(&c);
    assert_eq!(before.len(), 2);
    c.restart();
    assert_eq!(without_folder(list(&c)), without_folder(before));
}

#[test]
fn items_of_a_session() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    let session = imported(&c, &agent, S1);
    let id = session["id"].as_str().unwrap();
    let path = format!("/api/sessions/{id}/items");

    let r = get(&c, &path);
    assert_eq!(r.status, 200, "{}", r.body);
    let v = r.json();
    assert_eq!(
        v["items"],
        json!([{"type": "user", "text": "hi"}, {"type": "assistant", "text": "hello"}])
    );
    assert_eq!(v["unavailable"], false);
    // The history's title and time replace the ones the list had.
    let mut updated = session.clone();
    updated["title"] = json!("First, renamed");
    updated["updatedAt"] = json!(START + 100);
    assert_eq!(
        without_folder(v["session"].clone()),
        without_folder(updated.clone())
    );
    assert_eq!(
        without_folder(list(&c)),
        without_folder(vec![updated.clone()])
    );

    let mut gone = script();
    gone["history"][S1] = json!({"error": {"kind": "history_missing"}});
    write_script(&c, &gone);
    let r = get(&c, &path);
    assert_eq!(r.status, 200, "{}", r.body);
    let v2 = r.json();
    assert_eq!(v2["items"], json!([]));
    assert_eq!(v2["unavailable"], true);
    assert_eq!(
        without_folder(v2["session"].clone()),
        without_folder(updated)
    );

    write_script(&c, &script());
    let r = get(&c, &path);
    assert_eq!(r.status, 200, "{}", r.body);
    // `seq` too: a folder `session.patch` the core sends in the background moves it on.
    let (mut again, mut first) = (without_folder(r.json()), without_folder(v.clone()));
    let (seq_again, seq_first) = (again["seq"].as_u64().unwrap(), v["seq"].as_u64().unwrap());
    assert!(seq_again >= seq_first, "{seq_again} < {seq_first}");
    again.as_object_mut().unwrap().remove("seq");
    first.as_object_mut().unwrap().remove("seq");
    assert_eq!(again, first);

    let r = get(&c, "/api/sessions/01JF9Q0000000000000000000/items");
    assert_error(&r, 404, "SESSION_NOT_FOUND", "Session not found.");
}

#[test]
fn delete_a_session_then_add_it_back() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    let session = imported(&c, &agent, S1);
    let other = imported(&c, &agent, S2);
    let path = format!("/api/sessions/{}", session["id"].as_str().unwrap());
    let hash = script_hash(&c);

    let r = send(&c, "DELETE", &path, None);
    assert_eq!(r.status, 204, "{}", r.body);
    assert_eq!(r.body, "");
    assert_eq!(without_folder(list(&c)), without_folder(vec![other]));

    let r = send(&c, "DELETE", &path, None);
    assert_error(&r, 404, "SESSION_NOT_FOUND", "Session not found.");
    assert_eq!(script_hash(&c), hash);

    let back = imported(&c, &agent, S1);
    assert_eq!(back["agentSessionId"], S1);
    assert_ne!(back["id"], session["id"]);
}

#[test]
fn existing_sessions() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    imported(&c, &agent, S4);
    let r = get(&c, &existing_path(&agent, &work_text(&c)));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(
        r.json(),
        json!({"sessions": [
            {"agentSessionId": S2, "title": "Second", "updatedAt": START + 30, "added": false},
            {"agentSessionId": S4, "title": "Fourth", "updatedAt": START + 20, "added": true},
            {"agentSessionId": S1, "title": "First", "updatedAt": START + 10, "added": false},
            {"agentSessionId": S3, "title": "Third", "updatedAt": null, "added": false},
        ]})
    );
    for s in r.json()["sessions"].as_array().unwrap() {
        assert_eq!(keys(s), ["added", "agentSessionId", "title", "updatedAt"]);
    }
}

#[test]
fn existing_sessions_errors() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    let off = add_agent(&c, Some("~/.claude-off"), "Off");
    let work = work_text(&c);

    let r = get(&c, &existing_path("01JF9Q0000000000000000000", &work));
    assert_error(&r, 404, "AGENT_NOT_FOUND", "Agent not found.");

    let agents = get(&c, "/api/agents").json();
    let hint = agents["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == off.as_str())
        .unwrap()["hint"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(!hint.is_empty());
    let r = get(&c, &existing_path(&off, &work));
    assert_error(&r, 409, "AGENT_UNAVAILABLE", &hint);

    let r = get(&c, &existing_path(&agent, "relative"));
    assert_error(
        &r,
        400,
        "CWD_NOT_ABSOLUTE",
        "relative isn't an absolute path.",
    );

    let base = format!("/api/agents/{agent}/existing-sessions");
    for path in [
        base.clone(),
        format!("{base}?cwd="),
        format!("{base}?cwd=a&cwd=b"),
    ] {
        let r = get(&c, &path);
        assert_error(&r, 400, "CWD_NOT_ABSOLUTE", "\"\" isn't an absolute path.");
    }

    let missing = c
        .dir
        .path()
        .join("work")
        .join("missing")
        .display()
        .to_string();
    let r = get(&c, &existing_path(&agent, &missing));
    assert_error(
        &r,
        400,
        "CWD_NOT_FOUND",
        &format!("{missing} doesn't exist or isn't a folder."),
    );

    let mut failing = script();
    failing["listError"] = json!({"kind": "protocol", "message": "x"});
    write_script(&c, &failing);
    let r = get(&c, &existing_path(&agent, &work));
    assert_error(&r, 424, "LIST_FAILED", "Unexpected reply from the CLI: x");
}

fn log_path(c: &TestCore) -> PathBuf {
    c.dir.path().join("script.log")
}

/// How many times the script's log has the call `name`.
fn logged(c: &TestCore, name: &str) -> usize {
    fs::read_to_string(log_path(c))
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|call| call["call"] == name)
        .count()
}

/// Starts a session in the work folder whose running CLI lists S1 and S2 with titles of its own,
/// and logs the calls from then on. Returns its id.
fn running(c: &TestCore, agent_id: &str) -> String {
    let mut script = script();
    script["log"] = json!(log_path(c));
    script["live"] = json!({"listExisting": {"reply": "ok", "existing": [
        {"agentSessionId": S1, "title": "Live first", "updatedAt": START + 1},
        {"agentSessionId": S2, "title": "Live second", "updatedAt": START + 2},
    ]}});
    write_script(c, &script);
    let body = json!({"agentId": agent_id, "cwd": work_text(c), "text": ""}).to_string();
    let r = send(c, "POST", "/api/sessions", Some(&body));
    assert_eq!(r.status, 201, "{}", r.body);
    r.json()["id"].as_str().unwrap().to_string()
}

fn import_body_with(agent_id: &str, agent_session_id: &str, cwd: &str, session: Value) -> String {
    let body = import_body(agent_id, agent_session_id, cwd);
    let mut body: Value = serde_json::from_str(&body).unwrap();
    body["session"] = session;
    body.to_string()
}

#[test]
fn existing_sessions_take_a_session() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    let id = running(&c, &agent);
    let path = existing_path(&agent, &work_text(&c));

    let r = get(&c, &format!("{path}&session={id}"));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(
        r.json(),
        json!({"sessions": [
            {"agentSessionId": S2, "title": "Live second", "updatedAt": START + 2, "added": false},
            {"agentSessionId": S1, "title": "Live first", "updatedAt": START + 1, "added": false},
        ]})
    );
    assert_eq!(logged(&c, "live_list_existing"), 1);
    assert_eq!(logged(&c, "list_existing"), 0);

    // Without one, or with one that says nothing, the driver lists; the folder is still read.
    for (n, extra) in ["", "&session=", "&session=nope", "&session=a&session=b"]
        .into_iter()
        .enumerate()
    {
        let r = get(&c, &format!("{path}{extra}"));
        assert_eq!(r.status, 200, "{extra}: {}", r.body);
        assert_eq!(session_ids(&r), [S2, S4, S1, S3], "{extra}");
        assert_eq!(logged(&c, "list_existing"), n + 1, "{extra}");
    }
    assert_eq!(logged(&c, "live_list_existing"), 1);

    // It does not stand in for a folder that cannot be read.
    let r = get(
        &c,
        &format!("/api/agents/{agent}/existing-sessions?session={id}"),
    );
    assert_error(&r, 400, "CWD_NOT_ABSOLUTE", "\"\" isn't an absolute path.");
}

#[test]
fn import_takes_a_session() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    let id = running(&c, &agent);
    let work = work_text(&c);
    let post = |body: String| send(&c, "POST", "/api/sessions/import", Some(&body));

    let r = post(import_body_with(&agent, S1, &work, json!(id)));
    assert_eq!(r.status, 201, "{}", r.body);
    let v = r.json();
    assert_eq!(v["agentSessionId"], S1);
    assert_eq!(v["title"], "Live first");
    assert_eq!(v["updatedAt"], START + 1);
    assert_eq!(logged(&c, "live_list_existing"), 1);
    assert_eq!(logged(&c, "list_existing"), 0);

    // Without one the driver is asked, and the answer has the same shape.
    let r = post(import_body(&agent, S2, &work));
    assert_eq!(r.status, 201, "{}", r.body);
    assert_eq!(keys(&r.json()), keys(&v));
    assert_eq!(r.json()["title"], "Second");
    assert_eq!(logged(&c, "live_list_existing"), 1);
    assert_eq!(logged(&c, "list_existing"), 1);
}

#[test]
fn import_ignores_a_session_that_is_no_string() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    running(&c, &agent);
    let work = work_text(&c);
    for (id, title, session) in [(S1, "First", json!(5)), (S2, "Second", Value::Null)] {
        let body = import_body_with(&agent, id, &work, session);
        let r = send(&c, "POST", "/api/sessions/import", Some(&body));
        assert_eq!(r.status, 201, "{body}: {}", r.body);
        assert_eq!(r.json()["title"], title);
    }
    assert_eq!(logged(&c, "live_list_existing"), 0);
    assert_eq!(logged(&c, "list_existing"), 2);
}

#[test]
fn import_a_session() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    let r = import(&c, &agent, S2);
    assert_eq!(r.status, 201, "{}", r.body);
    let v = r.json();
    assert_eq!(v["agentId"], agent.as_str());
    assert_eq!(v["agentSessionId"], S2);
    assert_eq!(v["title"], "Second");
    assert_eq!(v["updatedAt"], START + 30);
    assert_eq!(v["id"].as_str().unwrap().len(), 26);
    assert_eq!(without_folder(list(&c)), without_folder(vec![v]));
}

#[test]
fn import_bad_bodies() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    let work = work_text(&c);
    let cases = [
        ("[]".to_string(), "The body must be a JSON object."),
        ("not json".to_string(), "The body must be a JSON object."),
        (
            json!({"agentSessionId": S1, "cwd": work}).to_string(),
            "\"agentId\" must be a string.",
        ),
        (
            json!({"agentId": agent, "agentSessionId": 1, "cwd": work}).to_string(),
            "\"agentSessionId\" must be a string.",
        ),
        (
            json!({"agentId": agent, "agentSessionId": S1}).to_string(),
            "\"cwd\" must be a string.",
        ),
    ];
    for (body, message) in cases {
        let r = send(&c, "POST", "/api/sessions/import", Some(&body));
        assert_error(&r, 400, "BAD_REQUEST", message);
    }
    assert!(list(&c).is_empty());
}

#[test]
fn import_errors() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    let off = add_agent(&c, Some("~/.claude-off"), "Off");
    let work = work_text(&c);
    let post = |body: String| send(&c, "POST", "/api/sessions/import", Some(&body));

    imported(&c, &agent, S1);
    let r = import(&c, &agent, S1);
    assert_error(
        &r,
        409,
        "ALREADY_ADDED",
        "This session is already in the list.",
    );

    let r = post(import_body(&agent, "../x", &work));
    assert_error(&r, 400, "BAD_SESSION_ID", "Not a valid session id.");

    let unknown = "8f1c2a4e-0000-4000-8000-000000000009";
    let r = post(import_body(&agent, unknown, &work));
    assert_error(
        &r,
        404,
        "SESSION_NOT_IN_FOLDER",
        "This session isn't in that folder.",
    );

    let r = post(import_body(&off, S2, &work));
    assert_eq!(r.status, 409, "{}", r.body);
    assert_eq!(r.code(), "AGENT_UNAVAILABLE");

    let r = post(import_body("01JF9Q0000000000000000000", S2, &work));
    assert_error(&r, 404, "AGENT_NOT_FOUND", "Agent not found.");

    let r = post(import_body(&agent, S2, "relative"));
    assert_error(
        &r,
        400,
        "CWD_NOT_ABSOLUTE",
        "relative isn't an absolute path.",
    );
    assert_eq!(list(&c).len(), 1);
}

#[test]
fn without_a_home_folder_session_reads_fail() {
    let mut c = core();
    let agent = add_agent(&c, None, "Work");
    let session = imported(&c, &agent, S1);
    let id = session["id"].as_str().unwrap().to_string();
    c.no_home = true;
    c.restart();

    let work = work_text(&c);
    for r in [
        get(&c, &existing_path(&agent, &work)),
        send(
            &c,
            "POST",
            "/api/sessions/import",
            Some(&import_body(&agent, S2, &work)),
        ),
        get(&c, &format!("/api/sessions/{id}/items")),
    ] {
        assert_eq!(r.status, 500, "{}", r.body);
        assert_eq!(r.code(), "INTERNAL");
    }
    let log = fs::read_to_string(c.data_dir().join("logs").join("core.log")).unwrap();
    assert!(log.contains("Cannot find the home folder."), "{log}");

    // Without a home the agent's status differs: compare the session by id.
    let ids: Vec<Value> = list(&c).iter().map(|s| s["id"].clone()).collect();
    assert_eq!(ids, [session["id"].clone()]);
    let r = send(&c, "DELETE", &format!("/api/sessions/{id}"), None);
    assert_eq!(r.status, 204, "{}", r.body);
    assert!(list(&c).is_empty());
}

#[test]
fn removing_an_agent_removes_its_sessions() {
    let c = core();
    sign_in(&c, ".claude-two");
    let agent = add_agent(&c, None, "Work");
    let other = add_agent(&c, Some("~/.claude-two"), "Two");
    imported(&c, &agent, S1);
    imported(&c, &agent, S2);
    let kept = imported(&c, &other, S1);
    let hash = script_hash(&c);

    let r = send(&c, "DELETE", &format!("/api/agents/{agent}"), None);
    assert_eq!(r.status, 204, "{}", r.body);
    assert_eq!(without_folder(list(&c)), without_folder(vec![kept]));
    let left: i64 = c
        .db()
        .query_row(
            "SELECT COUNT(*) FROM sessions WHERE agent_id = ?1",
            [&agent],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(left, 0);
    assert_eq!(script_hash(&c), hash);
}

#[test]
fn session_writes_need_sign_in_and_same_origin() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    let session = imported(&c, &agent, S1);
    let id = running(&c, &agent);
    let before = without_folder(list(&c));
    let body = import_body_with(&agent, S2, &work_text(&c), json!(id));
    let writes = [
        ("POST", "/api/sessions/import".to_string()),
        (
            "DELETE",
            format!("/api/sessions/{}", session["id"].as_str().unwrap()),
        ),
        ("DELETE", format!("/api/agents/{agent}")),
    ];
    for (method, path) in &writes {
        let body = (*method == "POST").then_some(body.as_str());
        let r = c.req(method, path, &[JSON], body);
        assert_eq!(r.status, 401, "{method} {path}: {}", r.body);
        assert_eq!(r.code(), "UNAUTHORIZED");

        let r = c.req(
            method,
            path,
            &[JSON, ("Origin", "http://evil.example")],
            body,
        );
        assert_eq!(r.status, 403, "{method} {path}: {}", r.body);
        assert_eq!(r.code(), "CROSS_SITE");

        let r = c.req(method, path, &[("Authorization", &c.bearer())], body);
        assert_eq!(r.status, 415, "{method} {path}: {}", r.body);
    }
    // Nothing got through.
    assert_eq!(without_folder(list(&c)), before);
    assert_eq!(logged(&c, "live_list_existing"), 0);
}

#[test]
fn session_reads_need_sign_in_and_the_right_host() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    let session = imported(&c, &agent, S1);
    let reads = [
        "/api/sessions".to_string(),
        format!("/api/sessions/{}/items", session["id"].as_str().unwrap()),
        existing_path(&agent, &work_text(&c)),
        format!(
            "{}&session={}",
            existing_path(&agent, &work_text(&c)),
            running(&c, &agent)
        ),
    ];
    for path in &reads {
        let r = c.req("GET", path, &[], None);
        assert_eq!(r.status, 401, "{path}: {}", r.body);
        assert_eq!(r.code(), "UNAUTHORIZED");
        for title in ["First", "Second", "Live first", "Live second"] {
            assert!(!r.body.contains(title), "{path}: {}", r.body);
        }

        let r = c.req(
            "GET",
            path,
            &[("Host", "evil.example"), ("Authorization", &c.bearer())],
            None,
        );
        assert_eq!(r.status, 421, "{path}: {}", r.body);
        assert_eq!(r.code(), "BAD_HOST");
    }
    assert_eq!(logged(&c, "live_list_existing"), 0);
}
