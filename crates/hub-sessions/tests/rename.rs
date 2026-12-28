//! Renaming a session over real HTTP (PRD-30 I5): the route, its errors, the gates in front of
//! it, the name surviving a restart, and the name written back to the agent afterwards. Every
//! agent runs on the script driver (`Hooks::session_script`), never on a real CLI. The rule
//! that takes the agent's titles, the events, the timeouts and the queue of write-backs are
//! tested in `src/sessions/rename/tests.rs`.

#![cfg(feature = "testing")]

mod common;

use common::live::*;
use common::{JSON, START, TestCore, sign_in};
use serde_json::{Value, json};

const S1: &str = "11111111-1111-4111-8111-111111111111";

fn title_path(id: &str) -> String {
    format!("/api/sessions/{id}/title")
}

fn rename(c: &TestCore, id: &str, title: &str) -> common::Resp {
    let body = json!({ "title": title }).to_string();
    send(c, "PUT", &title_path(id), Some(&body))
}

/// The session `id` of `GET /api/sessions`.
fn listed(c: &TestCore, id: &str) -> Value {
    list(c)
        .into_iter()
        .find(|s| s["id"] == id)
        .unwrap_or_else(|| panic!("{id} is not listed"))
}

/// `(title, updated_at, title_by_user)` of a session as the database holds it.
fn stored(c: &TestCore, id: &str) -> (String, i64, i64) {
    c.db()
        .query_row(
            "SELECT title, updated_at, title_by_user FROM sessions WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap()
}

/// `v` without `folder`: the core asks git about the work folder in the background, so it may
/// change between two reads (`tests/folders.rs` tests it).
fn without_folder(mut v: Value) -> Value {
    v.as_object_mut().unwrap().remove("folder");
    v
}

/// A script with an ended session `S1` titled `title` in the work folder, and its history.
fn ended_script(title: &str, history_title: &str) -> Value {
    json!({
        "existing": [{"agentSessionId": S1, "title": title, "updatedAt": START - 100}],
        "history": {S1: {
            "items": [], "title": history_title, "titleByUser": false, "updatedAt": START - 100,
        }},
    })
}

/// `script` with its top-level `rename` (how the driver writes a name back) set.
fn renaming(mut script: Value, rename: Value) -> Value {
    script["rename"] = rename;
    script
}

/// The write-backs the driver was asked for, in order: `(call, title)`, the call `rename`
/// (offline) or `live_rename`.
fn renames(c: &TestCore) -> Vec<(String, String)> {
    calls(c)
        .iter()
        .filter(|v| v["call"] == "rename" || v["call"] == "live_rename")
        .map(|v| {
            (
                v["call"].as_str().unwrap().to_string(),
                v["title"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

fn core_log(c: &TestCore) -> String {
    std::fs::read_to_string(c.data_dir().join("logs").join("core.log")).unwrap_or_default()
}

/// The lines of the core's log about write-backs that failed.
fn failures(c: &TestCore) -> Vec<String> {
    core_log(c)
        .lines()
        .filter(|l| l.contains("Couldn't write the new name"))
        .map(str::to_string)
        .collect()
}

fn failure(id: &str, reason: &str) -> String {
    format!("Couldn't write the new name of session {id} back to Claude Code: {reason}")
}

/// A core with an agent and the ended session `S1`, imported; returns it and the session's id.
fn with_ended(title: &str) -> (TestCore, String, String) {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    write_script(&c, ended_script(title, title));
    let body = json!({ "agentId": agent, "agentSessionId": S1, "cwd": work_text(&c) });
    let r = send(&c, "POST", "/api/sessions/import", Some(&body.to_string()));
    assert_eq!(r.status, 201, "{}", r.body);
    let id = r.json()["id"].as_str().unwrap().to_string();
    (c, agent, id)
}

#[test]
fn rename_route() {
    let (c, _, id) = with_ended("Old");
    c.clock.advance(10);
    let r = rename(&c, &id, "  PRD-30 調查\n第二行  ");
    assert_eq!(r.status, 200, "{}", r.body);
    let renamed = r.json();
    assert_eq!(renamed["title"], "PRD-30 調查 第二行");
    assert_eq!(renamed["updatedAt"], START + 10);
    let row = listed(&c, &id);
    let keys = |v: &Value| v.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
    assert_eq!(keys(&renamed), keys(&row));
    assert_eq!(without_folder(renamed), without_folder(row));
    assert_eq!(
        stored(&c, &id),
        ("PRD-30 調查 第二行".into(), START + 10, 1)
    );
}

#[test]
fn rename_route_errors() {
    let (c, _, id) = with_ended("Old");
    let before = stored(&c, &id);
    for title in ["", "   ", "\n\t"] {
        let r = rename(&c, &id, title);
        assert_error(&r, 400, "BAD_REQUEST", "The name can't be empty.");
    }
    let r = rename(&c, &id, &"中".repeat(201));
    assert_error(
        &r,
        400,
        "BAD_REQUEST",
        "The name can be at most 200 characters.",
    );
    for body in ["[]", "\"x\"", "not json"] {
        let r = send(&c, "PUT", &title_path(&id), Some(body));
        assert_error(&r, 400, "BAD_REQUEST", "The body must be a JSON object.");
    }
    for body in ["{}", r#"{"title":1}"#, r#"{"title":null}"#] {
        let r = send(&c, "PUT", &title_path(&id), Some(body));
        assert_error(&r, 400, "BAD_REQUEST", "\"title\" must be a string.");
    }
    assert_eq!(stored(&c, &id), before);

    // The checks of the name come before the session is looked for.
    let missing = "01JF9Q0000000000000000000Z";
    let r = rename(&c, missing, "Name");
    assert_error(&r, 404, "SESSION_NOT_FOUND", "Session not found.");
    let r = rename(&c, missing, " ");
    assert_error(&r, 400, "BAD_REQUEST", "The name can't be empty.");

    let r = rename(&c, &id, &"中".repeat(200));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(stored(&c, &id).0, "中".repeat(200));
}

#[test]
fn rename_db_failure_is_500_and_writes_nothing() {
    let (c, _, id) = with_ended("Old");
    let before = stored(&c, &id);
    c.db()
        .execute_batch(
            "CREATE TRIGGER fail_rename BEFORE UPDATE OF title ON sessions
             BEGIN SELECT RAISE(FAIL, 'boom'); END",
        )
        .unwrap();
    c.clock.advance(10);
    let r = rename(&c, &id, "New");
    assert_eq!(r.status, 500, "{}", r.body);
    assert_eq!(r.code(), "INTERNAL");
    c.db().execute_batch("DROP TRIGGER fail_rename").unwrap();
    assert_eq!(stored(&c, &id), before);

    // Nothing was written back: the next rename is the only one.
    write_script(
        &c,
        renaming(ended_script("Old", "Old"), json!({"result": "done"})),
    );
    let r = rename(&c, &id, "Real");
    assert_eq!(r.status, 200, "{}", r.body);
    wait_until("the write-back", || !renames(&c).is_empty());
    assert_eq!(renames(&c), [("rename".to_string(), "Real".to_string())]);
}

/// Waits until no turn of session `id` runs.
fn wait_turn_over(c: &TestCore, id: &str) {
    wait_until("the turn to end", || listed(c, id)["turnRunning"] == false);
}

#[test]
fn same_name_is_no_rename() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    write_script(&c, live(json!({}), on_prompt(json!([turn_done()]))));
    let id = create(&c, &agent, "Fix bug ")["id"]
        .as_str()
        .unwrap()
        .to_string();
    wait_turn_over(&c, &id);
    let before = stored(&c, &id);
    assert_eq!(before, ("Fix bug ".into(), START, 0));
    c.clock.advance(10);

    // (1) The same name once normalized, or exactly as stored: nothing changes.
    for title in ["Fix bug", "Fix bug "] {
        let r = rename(&c, &id, title);
        assert_eq!(r.status, 200, "{}", r.body);
        assert_eq!(r.json()["title"], "Fix bug ");
        assert_eq!(r.json()["updatedAt"], START);
        assert_eq!(stored(&c, &id), before);
    }

    // (2) Still not the user's name: the agent's next title is taken.
    let title = ev("title", json!({"title": "Agent title", "byUser": false}));
    write_script(&c, live(json!({}), on_prompt(json!([title, turn_done()]))));
    let r = send(
        &c,
        "POST",
        &format!("/api/sessions/{id}/prompts"),
        Some(r#"{"text":"go"}"#),
    );
    assert_eq!(r.status, 202, "{}", r.body);
    wait_until("the agent's title", || {
        listed(&c, &id)["title"] == "Agent title"
    });
    assert_eq!(stored(&c, &id).2, 0);

    // (3) Nothing above was written back: the next rename is the only one.
    write_script(&c, live(json!({}), json!({"rename": {"reply": "ok"}})));
    let r = rename(&c, &id, "Sep");
    assert_eq!(r.status, 200, "{}", r.body);
    wait_until("the write-back", || !renames(&c).is_empty());
    assert_eq!(
        renames(&c),
        [("live_rename".to_string(), "Sep".to_string())]
    );
}

#[test]
fn rename_needs_sign_in_same_origin_and_unlocked() {
    let c = core_with(|c| c.base_hooks_mut().lock_idle_secs = Some(6));
    let agent = add_agent(&c, None, "Work");
    write_script(&c, ended_script("Old", "Old"));
    let body = json!({ "agentId": agent, "agentSessionId": S1, "cwd": work_text(&c) });
    let r = send(&c, "POST", "/api/sessions/import", Some(&body.to_string()));
    assert_eq!(r.status, 201, "{}", r.body);
    let id = r.json()["id"].as_str().unwrap().to_string();
    let before = stored(&c, &id);
    let (path, body) = (title_path(&id), r#"{"title":"New"}"#);

    let r = c.req("PUT", &path, &[JSON], Some(body));
    assert_eq!(r.status, 401, "{}", r.body);
    assert_eq!(r.code(), "UNAUTHORIZED");

    let r = c.req(
        "PUT",
        &path,
        &[JSON, ("Origin", "http://evil.example")],
        Some(body),
    );
    assert_eq!(r.status, 403, "{}", r.body);
    assert_eq!(r.code(), "CROSS_SITE");

    let r = c.req("PUT", &path, &[("Authorization", &c.bearer())], Some(body));
    assert_eq!(r.status, 415, "{}", r.body);

    let cookie = sign_in(&c);
    c.clock.advance(6);
    let r = c.req("PUT", &path, &[("Cookie", &cookie), JSON], Some(body));
    assert_eq!(r.status, 423, "{}", r.body);
    assert_eq!(r.code(), "LOCKED");
    assert_eq!(r.json()["error"]["message"], "The Hub is locked.");

    assert_eq!(stored(&c, &id), before);
}

#[test]
fn renamed_survives_a_restart() {
    let (mut c, _, id) = with_ended("Old");
    let r = rename(&c, &id, "Mine");
    assert_eq!(r.status, 200, "{}", r.body);
    c.restart();
    assert_eq!(listed(&c, &id)["title"], "Mine");
    // The agent's history holds another title, made up by the agent: the name stays.
    write_script(&c, ended_script("Old", "Agent's"));
    let view = items(&c, &id);
    assert_eq!(view["session"]["title"], "Mine");
    assert_eq!(listed(&c, &id)["title"], "Mine");
}

#[test]
fn rename_before_the_first_message() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    write_script(&c, live(json!({}), on_prompt(json!([turn_done()]))));
    let id = create(&c, &agent, "")["id"].as_str().unwrap().to_string();
    let r = rename(&c, &id, "Named");
    assert_eq!(r.status, 200, "{}", r.body);
    let r = send(
        &c,
        "POST",
        &format!("/api/sessions/{id}/prompts"),
        Some(r#"{"text":"First message"}"#),
    );
    assert_eq!(r.status, 202, "{}", r.body);
    assert_eq!(listed(&c, &id)["title"], "Named");
    assert_eq!(stored(&c, &id), ("Named".into(), START, 1));
}

/// A core with an agent and a running session, idle after its first turn; the script's
/// `live.rename` is `live_rename` (how the running agent takes a name). Returns the core and
/// the session's id.
fn with_running(live_rename: Value) -> (TestCore, String) {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    write_script(&c, running_script(live_rename, json!([turn_done()])));
    let id = create(&c, &agent, "hi")["id"].as_str().unwrap().to_string();
    wait_turn_over(&c, &id);
    (c, id)
}

fn running_script(live_rename: Value, steps: Value) -> Value {
    let mut script = live(json!({}), on_prompt(steps));
    script["live"]["rename"] = live_rename;
    script
}

/// Renames session `id` once more, with a write-back that fails with `sep` (`script` sets that
/// up), and waits for its line: every write-back before it is over then.
fn separate(c: &TestCore, id: &str, script: Value) {
    write_script(c, script);
    let r = rename(c, id, "Separator");
    assert_eq!(r.status, 200, "{}", r.body);
    wait_until("the separator's failure", || {
        failures(c).iter().any(|l| l.ends_with("sep"))
    });
}

#[test]
fn offline_rename_writes_back() {
    let (c, _, id) = with_ended("Old");
    write_script(
        &c,
        renaming(ended_script("Old", "Old"), json!({"result": "done"})),
    );
    let r = rename(&c, &id, " New\nname ");
    assert_eq!(r.status, 200, "{}", r.body);
    wait_until("the write-back", || !renames(&c).is_empty());
    let call = calls(&c)
        .into_iter()
        .find(|v| v["call"] == "rename")
        .unwrap();
    assert_eq!(
        call,
        json!({"call": "rename", "agentSessionId": S1, "title": "New name"})
    );
    let sep = json!({"error": {"kind": "io", "message": "sep"}});
    separate(&c, &id, renaming(ended_script("Old", "Old"), sep));
    assert_eq!(failures(&c).len(), 1, "{:?}", failures(&c));
    assert_eq!(
        renames(&c),
        [
            ("rename".to_string(), "New name".to_string()),
            ("rename".to_string(), "Separator".to_string())
        ]
    );
}

#[test]
fn live_rename_writes_back() {
    let (c, id) = with_running(json!({"reply": "ok"}));
    let r = rename(&c, &id, "New\tname");
    assert_eq!(r.status, 200, "{}", r.body);
    wait_until("the write-back", || !renames(&c).is_empty());
    let call = calls(&c)
        .into_iter()
        .find(|v| v["call"] == "live_rename")
        .unwrap();
    assert_eq!(
        call,
        json!({"call": "live_rename", "agentSessionId": AS, "title": "New name"})
    );
    let sep = json!({"reply": "reject", "message": "sep"});
    separate(&c, &id, running_script(sep, json!([turn_done()])));
    assert_eq!(failures(&c).len(), 1, "{:?}", failures(&c));
    assert!(renames(&c).iter().all(|r| r.0 == "live_rename"));
}

#[test]
fn rename_during_a_turn_does_not_stop_it() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    let steps = json!([delay(1500), turn_done()]);
    write_script(&c, running_script(json!({"reply": "ok"}), steps));
    let id = create(&c, &agent, "hi")["id"].as_str().unwrap().to_string();
    wait_until("the turn to run", || listed(&c, &id)["turnRunning"] == true);
    let r = rename(&c, &id, "New");
    assert_eq!(r.status, 200, "{}", r.body);
    wait_turn_over(&c, &id);
    assert_eq!(listed(&c, &id)["attention"], "done");
    let view = items(&c, &id);
    assert_eq!(view["turnRunning"], false);
    assert!(!call_names(&c).contains(&"interrupt".to_string()));
    assert_eq!(
        renames(&c),
        [("live_rename".to_string(), "New".to_string())]
    );
}

#[test]
fn live_not_supported_is_quiet() {
    let (c, id) = with_running(json!({"reply": "not_supported"}));
    let r = rename(&c, &id, "New");
    assert_eq!(r.status, 200, "{}", r.body);
    wait_until("the agent to be asked", || !renames(&c).is_empty());
    let sep = json!({"reply": "reject", "message": "sep"});
    separate(&c, &id, running_script(sep, json!([turn_done()])));
    assert_eq!(failures(&c).len(), 1, "{:?}", failures(&c));
    // Nothing went the offline way.
    assert_eq!(
        renames(&c),
        [
            ("live_rename".to_string(), "New".to_string()),
            ("live_rename".to_string(), "Separator".to_string())
        ]
    );
}

#[test]
fn failed_write_back_is_logged() {
    let (c, _, id) = with_ended("Old");
    let error = json!({"error": {"kind": "io", "message": "disk full"}});
    write_script(&c, renaming(ended_script("Old", "Old"), error));
    let r = rename(&c, &id, "New");
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(listed(&c, &id)["title"], "New");
    let line = failure(&id, "couldn't write the agent's record: disk full");
    wait_until("the failure to be logged", || {
        failures(&c).iter().any(|l| l.ends_with(&line))
    });
    assert_eq!(stored(&c, &id), ("New".into(), START, 1));
}

#[test]
fn refused_live_rename_is_logged() {
    let (c, id) = with_running(json!({"reply": "reject", "message": "no"}));
    let r = rename(&c, &id, "New");
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(listed(&c, &id)["title"], "New");
    let line = failure(&id, "the agent refused: no");
    wait_until("the failure to be logged", || {
        failures(&c).iter().any(|l| l.ends_with(&line))
    });
    assert_eq!(
        renames(&c),
        [("live_rename".to_string(), "New".to_string())]
    );
}

#[test]
fn not_supported_is_quiet() {
    let (c, _, id) = with_ended("Old");
    write_script(
        &c,
        renaming(
            ended_script("Old", "Old"),
            json!({"result": "not_supported"}),
        ),
    );
    let r = rename(&c, &id, "New");
    assert_eq!(r.status, 200, "{}", r.body);
    wait_until("the agent to be asked", || !renames(&c).is_empty());
    let sep = json!({"error": {"kind": "io", "message": "sep"}});
    separate(&c, &id, renaming(ended_script("Old", "Old"), sep));
    assert_eq!(failures(&c).len(), 1, "{:?}", failures(&c));
    assert_eq!(
        renames(&c),
        [
            ("rename".to_string(), "New".to_string()),
            ("rename".to_string(), "Separator".to_string())
        ]
    );
}

#[test]
fn renaming_again_to_the_same_name_does_nothing() {
    let (c, _, id) = with_ended("Old");
    write_script(
        &c,
        renaming(ended_script("Old", "Old"), json!({"result": "done"})),
    );
    c.clock.advance(10);
    let first = rename(&c, &id, "Same");
    assert_eq!(first.status, 200, "{}", first.body);
    c.clock.advance(10);
    let again = rename(&c, &id, "Same");
    assert_eq!(again.status, 200, "{}", again.body);
    assert_eq!(again.json()["updatedAt"], START + 10);
    assert_eq!(stored(&c, &id), ("Same".into(), START + 10, 1));
    // A later rename shows the write-backs before it are over.
    let r = rename(&c, &id, "Other");
    assert_eq!(r.status, 200, "{}", r.body);
    wait_until("the write-backs", || renames(&c).len() >= 2);
    assert_eq!(
        renames(&c),
        [
            ("rename".to_string(), "Same".to_string()),
            ("rename".to_string(), "Other".to_string())
        ]
    );
}
