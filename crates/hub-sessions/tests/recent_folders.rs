//! `GET /api/agents/{id}/recent-folders` over real HTTP, and the sessions that fill it: new ones
//! and ones added from the agent's own list. Every agent runs on the script driver
//! (`Hooks::session_script`), never on a real CLI.

#![cfg(feature = "testing")]

mod common;

use std::fs;

use common::live::*;
use common::{TestCore, sign_in};
use serde_json::{Value, json};

/// An agent id no agent has.
const MISSING: &str = "01JF9Q0000000000000000000";

fn path_of(agent_id: &str) -> String {
    format!("/api/agents/{agent_id}/recent-folders")
}

/// The paths of the agent's recent folders, in the order the core gives them.
fn folders(c: &TestCore, agent_id: &str) -> Vec<String> {
    let r = get(c, &path_of(agent_id));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.header("content-type"), Some("application/json"));
    r.json()["folders"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap().to_string())
        .collect()
}

/// `work/<name>`, made on disk; its path as typed.
fn folder(c: &TestCore, name: &str) -> String {
    let dir = work(c).join(name);
    fs::create_dir_all(&dir).unwrap();
    dir.display().to_string()
}

/// A new agent's id for every start, so one agent can start more than one session.
fn any_script() -> Value {
    live(json!({"agentSessionId": null}), json!({}))
}

/// [`any_script`] with these sessions to add, in every folder.
fn script_with_existing(ids: &[String]) -> Value {
    let mut s = any_script();
    s["existing"] = ids
        .iter()
        .map(|id| json!({"agentSessionId": id, "title": id, "updatedAt": null}))
        .collect();
    s
}

fn session_id(i: usize) -> String {
    format!("8f1c2a4e-0000-4000-8000-{i:012}")
}

/// Starts a new session in `cwd`; the response.
fn start_in(c: &TestCore, agent_id: &str, cwd: &str) -> Value {
    let r = send(
        c,
        "POST",
        "/api/sessions",
        Some(&create_body(agent_id, cwd, "")),
    );
    assert_eq!(r.status, 201, "{}", r.body);
    r.json()
}

fn import_body(agent_id: &str, agent_session_id: &str, cwd: &str) -> String {
    json!({ "agentId": agent_id, "agentSessionId": agent_session_id, "cwd": cwd }).to_string()
}

/// Adds the agent's session `agent_session_id` from `cwd`; the response.
fn add_in(c: &TestCore, agent_id: &str, agent_session_id: &str, cwd: &str) -> Value {
    let body = import_body(agent_id, agent_session_id, cwd);
    let r = send(c, "POST", "/api/sessions/import", Some(&body));
    assert_eq!(r.status, 201, "{}", r.body);
    r.json()
}

fn cwd(session: &Value) -> String {
    session["cwd"].as_str().unwrap().to_string()
}

/// Adds an agent for `~/.claude-two`, signed in.
fn add_two(c: &TestCore) -> String {
    let dir = c.home().join(".claude-two");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(".credentials.json"), "").unwrap();
    add_agent(c, Some(&dir.display().to_string()), "Two")
}

/// A core whose agent `Work` has used `a`, then `b`: its list is `[b, a]`. Returns the agent's
/// id and the paths of `a` and `b` as the core wrote them.
fn core_with_two_folders() -> (TestCore, String, String, String) {
    let c = core();
    write_script(&c, any_script());
    let agent = add_agent(&c, None, "Work");
    let a = cwd(&start_in(&c, &agent, &folder(&c, "a")));
    let b = cwd(&start_in(&c, &agent, &folder(&c, "b")));
    assert_eq!(folders(&c, &agent), [b.clone(), a.clone()]);
    (c, agent, a, b)
}

#[test]
fn lists_each_agents_folders_newest_first() {
    let c = core();
    write_script(&c, any_script());
    let work_agent = add_agent(&c, None, "Work");
    let two = add_two(&c);
    let a = cwd(&start_in(&c, &work_agent, &folder(&c, "a")));
    let b = cwd(&start_in(&c, &work_agent, &folder(&c, "b")));
    let cc = cwd(&start_in(&c, &two, &folder(&c, "c")));

    let r = get(&c, &path_of(&work_agent));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.header("content-type"), Some("application/json"));
    assert_eq!(
        r.json(),
        json!({"folders": [{"path": b, "used": 2}, {"path": a, "used": 1}]})
    );
    let r = get(&c, &path_of(&two));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json(), json!({"folders": [{"path": cc, "used": 3}]}));
}

#[test]
fn an_unused_agent_has_none() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    let r = get(&c, &path_of(&agent));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.header("content-type"), Some("application/json"));
    assert_eq!(r.json(), json!({"folders": []}));
}

#[test]
fn new_and_added_sessions_both_count() {
    let c = core();
    write_script(&c, script_with_existing(&[session_id(1), session_id(2)]));
    let agent = add_agent(&c, None, "Work");
    let (a_dir, b_dir) = (folder(&c, "a"), folder(&c, "b"));

    let a = cwd(&start_in(&c, &agent, &a_dir));
    assert_eq!(folders(&c, &agent), std::slice::from_ref(&a));
    let b = cwd(&add_in(&c, &agent, &session_id(1), &b_dir));
    assert_eq!(folders(&c, &agent), [b.clone(), a.clone()]);
    start_in(&c, &agent, &a_dir);
    assert_eq!(folders(&c, &agent), [a.clone(), b.clone()]);
    add_in(&c, &agent, &session_id(2), &b_dir);
    assert_eq!(folders(&c, &agent), [b, a]);
}

#[test]
fn failed_starts_leave_the_list_alone() {
    let (c, agent, a, b) = core_with_two_folders();
    let before = vec![b, a];
    let c_dir = folder(&c, "c");

    let missing = work(&c).join("missing").display().to_string();
    let r = send(
        &c,
        "POST",
        "/api/sessions",
        Some(&create_body(&agent, &missing, "")),
    );
    assert_eq!(r.status, 400, "{}", r.body);
    assert_eq!(r.code(), "CWD_NOT_FOUND");
    assert_eq!(folders(&c, &agent), before);

    write_script(
        &c,
        live(
            json!({"error": {"kind": "spawn", "message": "x"}}),
            json!({}),
        ),
    );
    let r = send(
        &c,
        "POST",
        "/api/sessions",
        Some(&create_body(&agent, &c_dir, "")),
    );
    assert_eq!(r.status, 424, "{}", r.body);
    assert_eq!(r.code(), "AGENT_START_FAILED");
    assert_eq!(folders(&c, &agent), before);

    let body = import_body(&agent, &session_id(9), &c_dir);
    let r = send(&c, "POST", "/api/sessions/import", Some(&body));
    assert_eq!(r.status, 404, "{}", r.body);
    assert_eq!(r.code(), "SESSION_NOT_IN_FOLDER");
    assert_eq!(folders(&c, &agent), before);

    write_script(&c, any_script());
    let sessions = list(&c).len();
    c.db()
        .execute_batch(
            "CREATE TRIGGER fail_recent BEFORE INSERT ON recent_folders
             BEGIN SELECT RAISE(FAIL, 'boom'); END",
        )
        .unwrap();
    let r = send(
        &c,
        "POST",
        "/api/sessions",
        Some(&create_body(&agent, &c_dir, "")),
    );
    assert_eq!(r.status, 500, "{}", r.body);
    assert_eq!(r.code(), "INTERNAL");
    assert_eq!(list(&c).len(), sessions);
    assert_eq!(folders(&c, &agent), before);
    c.db().execute_batch("DROP TRIGGER fail_recent").unwrap();
    assert_eq!(folders(&c, &agent), before);
}

#[test]
fn keeps_thirty() {
    let c = core();
    let ids: Vec<String> = (0..=30).map(session_id).collect();
    write_script(&c, script_with_existing(&ids));
    let agent = add_agent(&c, None, "Work");
    let mut used = Vec::new();
    for (i, id) in ids.iter().enumerate() {
        let dir = folder(&c, &format!("f{i:02}"));
        used.push(cwd(&add_in(&c, &agent, id, &dir)));
    }

    let list = folders(&c, &agent);
    assert_eq!(list.len(), 30);
    assert_eq!(list.first(), used.last());
    assert_eq!(list.last(), used.get(1));
    assert!(!list.contains(&used[0]));
}

#[test]
fn another_client_sees_the_same_list() {
    let (c, agent, _, _) = core_with_two_folders();
    let cookie = sign_in(&c);
    let path = path_of(&agent);
    let by_token = get(&c, &path);
    let by_cookie = c.req("GET", &path, &[("Cookie", &cookie)], None);
    assert_eq!(by_token.status, 200, "{}", by_token.body);
    assert_eq!(by_cookie.status, 200, "{}", by_cookie.body);
    assert_eq!(by_cookie.json(), by_token.json());
}

#[test]
fn the_list_survives_a_restart() {
    let (mut c, agent, a, b) = core_with_two_folders();
    c.restart();
    assert_eq!(folders(&c, &agent), [b, a]);
}

/// `live` with a new agent's id for every start, and `history` for the given agents' ids, so
/// those sessions can be resumed.
fn resumable_script(agent_sessions: &[&Value]) -> Value {
    let mut script = any_script();
    let mut history = serde_json::Map::new();
    for s in agent_sessions {
        history.insert(s.as_str().unwrap().to_string(), json!({"items": []}));
    }
    script["history"] = Value::Object(history);
    script
}

#[test]
fn prompts_and_resumes_do_not_count() {
    let c = core();
    write_script(&c, resumable_script(&[]));
    let agent = add_agent(&c, None, "Work");
    let session_a = start_in(&c, &agent, &folder(&c, "a"));
    let a = cwd(&session_a);
    let id = session_a["id"].as_str().unwrap().to_string();
    write_script(&c, resumable_script(&[&session_a["agentSessionId"]]));
    let b = cwd(&start_in(&c, &agent, &folder(&c, "b")));
    let expected = vec![b, a];
    assert_eq!(folders(&c, &agent), expected);

    let r = send(
        &c,
        "POST",
        &format!("/api/sessions/{id}/prompts"),
        Some(r#"{"text":"hi"}"#),
    );
    assert_eq!(r.status, 202, "{}", r.body);
    assert_eq!(folders(&c, &agent), expected);

    let r = send(&c, "POST", &format!("/api/sessions/{id}/end"), Some("{}"));
    assert_eq!(r.status, 202, "{}", r.body);
    wait_until("the session to end", || {
        list(&c)
            .iter()
            .any(|s| s["id"] == id.as_str() && s["state"] == "ended")
    });
    assert_eq!(folders(&c, &agent), expected);

    let r = send(
        &c,
        "POST",
        &format!("/api/sessions/{id}/resume"),
        Some("{}"),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(folders(&c, &agent), expected);
}

#[test]
fn removing_an_agent_forgets_its_folders() {
    let (c, old, _, _) = core_with_two_folders();
    let two = add_two(&c);
    let cc = cwd(&start_in(&c, &two, &folder(&c, "c")));

    let r = send(&c, "DELETE", &format!("/api/agents/{old}"), None);
    assert_eq!(r.status, 204, "{}", r.body);
    let new = add_agent(&c, None, "Work");
    assert_ne!(new, old);
    assert_eq!(folders(&c, &new), Vec::<String>::new());
    let r = get(&c, &path_of(&old));
    assert_error(&r, 404, "AGENT_NOT_FOUND", "Agent not found.");
    assert_eq!(folders(&c, &two), [cc]);
    let rows: i64 = c
        .db()
        .query_row(
            "SELECT COUNT(*) FROM recent_folders WHERE agent_id = ?1",
            [&old],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(rows, 0);
}

#[test]
fn recent_folders_errors() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    let r = get(&c, &path_of(MISSING));
    assert_error(&r, 404, "AGENT_NOT_FOUND", "Agent not found.");

    // Last: with the table gone, starting a session fails too.
    c.db().execute("DROP TABLE recent_folders", []).unwrap();
    let r = get(&c, &path_of(&agent));
    assert_eq!(r.status, 500, "{}", r.body);
    assert_eq!(r.code(), "INTERNAL");
}

#[test]
fn the_agents_status_is_not_checked() {
    let c = core();
    write_script(&c, any_script());
    let agent = add_agent(&c, None, "Work");
    let a = cwd(&start_in(&c, &agent, &folder(&c, "a")));
    fs::remove_file(c.home().join(".claude").join(".credentials.json")).unwrap();
    assert_eq!(folders(&c, &agent), [a]);
}

#[test]
fn recent_folders_need_sign_in_and_unlocked() {
    let c = core_with(|c| c.base_hooks_mut().lock_idle_secs = Some(6));
    let agent = add_agent(&c, None, "Work");
    let path = path_of(&agent);

    let r = c.req("GET", &path, &[], None);
    assert_eq!(r.status, 401, "{}", r.body);
    assert_eq!(r.code(), "UNAUTHORIZED");

    let r = c.req(
        "GET",
        &path,
        &[("Host", "evil.example"), ("Authorization", &c.bearer())],
        None,
    );
    assert_eq!(r.status, 421, "{}", r.body);
    assert_eq!(r.code(), "BAD_HOST");

    let cookie = sign_in(&c);
    let r = c.req("GET", &path, &[("Cookie", &cookie)], None);
    assert_eq!(r.status, 200, "{}", r.body);
    c.clock.advance(6);
    let r = c.req("GET", &path, &[("Cookie", &cookie)], None);
    assert_eq!(r.status, 423, "{}", r.body);
    assert_eq!(r.code(), "LOCKED");
    assert_eq!(r.json()["error"]["message"], "The Hub is locked.");
}

/// Windows tells folders apart without case: the same folder written two ways is one entry,
/// shown the way it was written last.
#[cfg(windows)]
#[test]
fn case_only_differences_are_one_folder() {
    let c = core();
    write_script(&c, script_with_existing(&[session_id(1), session_id(2)]));
    let agent = add_agent(&c, None, "Work");
    add_in(&c, &agent, &session_id(1), &work_text(&c).to_uppercase());
    let last = cwd(&add_in(
        &c,
        &agent,
        &session_id(2),
        &work_text(&c).to_lowercase(),
    ));
    assert_eq!(folders(&c, &agent), [last]);
}

/// The `used` of each of the agent's recent folders, in the order the core gives them.
fn used_of(c: &TestCore, agent_id: &str) -> Vec<i64> {
    let r = get(c, &path_of(agent_id));
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["folders"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["used"].as_i64().unwrap())
        .collect()
}

#[test]
fn each_folder_has_a_number_that_orders_every_agent_together() {
    let c = core();
    write_script(&c, any_script());
    let work_agent = add_agent(&c, None, "Work");
    let two = add_two(&c);
    start_in(&c, &work_agent, &folder(&c, "a"));
    start_in(&c, &two, &folder(&c, "c"));
    start_in(&c, &work_agent, &folder(&c, "b"));

    let work = used_of(&c, &work_agent);
    let other = used_of(&c, &two);
    assert_eq!(work.len(), 2);
    assert_eq!(other.len(), 1);
    // b, then a: newest first, and the session in `c` came between them.
    assert!(work[0] > other[0], "{work:?} {other:?}");
    assert!(other[0] > work[1], "{work:?} {other:?}");
}
