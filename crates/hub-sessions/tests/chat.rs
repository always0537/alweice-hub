#![cfg(feature = "testing")]

mod common;

use common::JSON;
use common::TestCore;
use common::live::*;
use serde_json::{Value, json};

#[test]
fn create_a_session() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    let body = create_body(&agent, &work_text(&c), "hi");
    let r = send(&c, "POST", "/api/sessions", Some(&body));
    assert_eq!(r.status, 201, "{}", r.body);
    let session = r.json();
    assert_eq!(session["state"], "running");
    assert_eq!(session["agentId"], agent.as_str());
    assert_eq!(session["agentSessionId"], AS);
    assert_eq!(session["title"], "hi");
    let listed = list(&c);
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["id"], session["id"]);
}

fn path(id: &str, rest: &str) -> String {
    format!("/api/sessions/{id}/{rest}")
}

const MISSING: &str = "01JF9Q0000000000000000000";

fn state_of(c: &TestCore, id: &str) -> String {
    list(c)
        .iter()
        .find(|s| s["id"] == id)
        .map(|s| s["state"].as_str().unwrap().to_string())
        .unwrap_or_default()
}

fn wait_ended(c: &TestCore, id: &str) {
    wait_until("the session to end", || state_of(c, id) == "ended");
}

/// On Windows a folder that is a running process's working folder cannot be removed (os error
/// 32), and the core runs `git -C <folder>` for every new folder.
fn wait_folder_looked_at(c: &TestCore, id: &str) {
    wait_until("git to answer for the working folder", || {
        list(c).iter().any(|s| {
            s["id"] == id
                && (s["folder"]["kind"] != "unknown" || !s["folder"]["gitError"].is_null())
        })
    });
}

fn wait_turn(c: &TestCore, id: &str, running: bool) {
    wait_until("the turn", || items(c, id)["turnRunning"] == running);
}

fn count(c: &TestCore, name: &str, agent_session: &Value) -> usize {
    calls(c)
        .iter()
        .filter(|call| call["call"] == name && call["agentSessionId"] == *agent_session)
        .count()
}

fn id_of(session: &Value) -> String {
    session["id"].as_str().unwrap().to_string()
}

#[test]
fn interrupt_a_session() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    write_script(
        &c,
        live(
            json!({"agentSessionId": null}),
            on_prompt(json!([delay(1_000_000)])),
        ),
    );
    let session = create(&c, &agent, "hi");
    let id = id_of(&session);
    let as_id = &session["agentSessionId"];
    let interrupt = path(&id, "interrupt");
    wait_turn(&c, &id, true);

    let r = send(&c, "POST", &interrupt, Some("{}"));
    assert_eq!(r.status, 202, "{}", r.body);
    assert_eq!(r.json(), json!({}));
    assert_eq!(count(&c, "interrupt", as_id), 1);
    wait_turn(&c, &id, false);

    let mut script = live(json!({"agentSessionId": null}), on_prompt(json!([])));
    script["live"]["interrupt"] = json!({"reply": "reject", "message": "busy"});
    write_script(&c, script);
    let r = send(
        &c,
        "POST",
        &path(&id, "prompts"),
        Some(r#"{"text":"again"}"#),
    );
    assert_eq!(r.status, 202, "{}", r.body);
    wait_turn(&c, &id, true);
    let r = send(&c, "POST", &interrupt, Some("{}"));
    assert_error(&r, 424, "AGENT_ERROR", "busy");
    assert_eq!(count(&c, "interrupt", as_id), 2);

    write_script(&c, live(json!({"agentSessionId": null}), json!({})));
    let idle = create(&c, &agent, "hi");
    let idle_id = id_of(&idle);
    wait_turn(&c, &idle_id, false);
    let r = send(&c, "POST", &path(&idle_id, "interrupt"), Some("{}"));
    assert_eq!(r.status, 202, "{}", r.body);
    assert_eq!(r.json(), json!({}));
    assert_eq!(count(&c, "interrupt", &idle["agentSessionId"]), 0);

    let r = send(&c, "POST", &interrupt, Some("[]"));
    assert_error(&r, 400, "BAD_REQUEST", "The body must be a JSON object.");
    let r = send(&c, "POST", &interrupt, None);
    assert_error(&r, 400, "BAD_REQUEST", "The body must be a JSON object.");
    let r = send(&c, "POST", &path(MISSING, "interrupt"), Some("{}"));
    assert_error(&r, 404, "SESSION_NOT_FOUND", "Session not found.");

    let r = send(&c, "POST", &path(&idle_id, "end"), Some("{}"));
    assert_eq!(r.status, 202, "{}", r.body);
    wait_ended(&c, &idle_id);
    let r = send(&c, "POST", &path(&idle_id, "interrupt"), Some("{}"));
    assert_error(&r, 409, "SESSION_ENDED", "This session has ended.");
}

fn stopped(c: &TestCore, agent_session: &Value) -> Vec<String> {
    calls(c)
        .iter()
        .filter(|call| call["call"] == "stop_task" && call["agentSessionId"] == *agent_session)
        .map(|call| call["taskId"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn stop_a_background_task() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    let items = json!([
        background_item("a", "shell", true),
        background_item("s", "scheduled", false),
        background_item("a b", "subagent", true),
    ]);
    let idle = json!([ev("background", json!({ "items": items })), turn_done()]);
    write_script(&c, live(json!({"agentSessionId": null}), on_prompt(idle)));
    let session = create(&c, &agent, "hi");
    let id = id_of(&session);
    let as_id = &session["agentSessionId"];
    wait_until("the background work", || {
        list(&c)
            .iter()
            .find(|s| s["id"] == id)
            .is_some_and(|s| s["background"].as_array().unwrap().len() == 3)
    });
    let stop = |task: &str| path(&id, &format!("background/{task}/stop"));

    let r = send(&c, "POST", &stop("a"), Some("{}"));
    assert_eq!(r.status, 202, "{}", r.body);
    assert_eq!(r.json(), json!({}));
    assert_eq!(stopped(&c, as_id), ["a"]);

    let r = send(&c, "POST", &stop("a%20b"), Some("{}"));
    assert_eq!(r.status, 202, "{}", r.body);
    assert_eq!(stopped(&c, as_id), ["a", "a b"]);

    let r = send(&c, "POST", &stop("s"), Some("{}"));
    assert_error(&r, 409, "TASK_NOT_STOPPABLE", "This work can't be stopped.");
    let r = send(&c, "POST", &stop("gone"), Some("{}"));
    assert_eq!(r.status, 202, "{}", r.body);
    assert_eq!(r.json(), json!({}));
    assert_eq!(stopped(&c, as_id), ["a", "a b"]);

    let mut script = live(json!({"agentSessionId": null}), json!({}));
    script["live"]["stopTask"] = json!([{"reply": "reject", "message": "busy"}]);
    write_script(&c, script);
    let r = send(&c, "POST", &stop("a"), Some("{}"));
    assert_error(&r, 424, "AGENT_ERROR", "busy");
    assert_eq!(stopped(&c, as_id), ["a", "a b", "a"]);

    let r = send(&c, "POST", &stop("a"), Some("[]"));
    assert_error(&r, 400, "BAD_REQUEST", "The body must be a JSON object.");
    let r = send(&c, "POST", &stop("a"), None);
    assert_error(&r, 400, "BAD_REQUEST", "The body must be a JSON object.");
    let r = send(&c, "POST", &path(MISSING, "background/a/stop"), Some("{}"));
    assert_error(&r, 404, "SESSION_NOT_FOUND", "Session not found.");

    let r = send(&c, "POST", &path(&id, "end"), Some("{}"));
    assert_eq!(r.status, 202, "{}", r.body);
    wait_ended(&c, &id);
    let r = send(&c, "POST", &stop("a"), Some("{}"));
    assert_error(&r, 409, "SESSION_ENDED", "This session has ended.");
    assert_eq!(stopped(&c, as_id), ["a", "a b", "a"]);
}

fn resumable_script(agent_sessions: &[&Value]) -> Value {
    let mut script = live(json!({"agentSessionId": null}), json!({}));
    let mut history = serde_json::Map::new();
    for s in agent_sessions {
        history.insert(s.as_str().unwrap().to_string(), json!({"items": []}));
    }
    script["history"] = Value::Object(history);
    script
}

#[test]
fn end_and_resume() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    write_script(&c, resumable_script(&[]));
    let session = create(&c, &agent, "hi");
    let id = id_of(&session);
    let as_id = session["agentSessionId"].clone();
    write_script(&c, resumable_script(&[&as_id]));

    let r = send(&c, "POST", &path(&id, "end"), Some("{}"));
    assert_eq!(r.status, 202, "{}", r.body);
    assert_eq!(r.json(), json!({}));
    let r = send(&c, "POST", &path(&id, "end"), Some("{}"));
    assert_eq!(r.status, 202, "{}", r.body);
    wait_ended(&c, &id);
    let r = send(&c, "POST", &path(&id, "end"), Some("{}"));
    assert_eq!(r.status, 202, "{}", r.body);
    assert_eq!(r.json(), json!({}));
    let r = send(&c, "POST", &path(MISSING, "end"), Some("{}"));
    assert_error(&r, 404, "SESSION_NOT_FOUND", "Session not found.");
    let r = send(&c, "POST", &path(&id, "end"), Some("[]"));
    assert_error(&r, 400, "BAD_REQUEST", "The body must be a JSON object.");

    let r = send(&c, "POST", &path(&id, "resume"), Some("{}"));
    assert_eq!(r.status, 200, "{}", r.body);
    let resumed = r.json();
    assert_eq!(resumed["id"], id.as_str());
    assert_eq!(resumed["state"], "running");
    let r = send(&c, "POST", &path(&id, "resume"), Some("{}"));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["id"], id.as_str());
    assert_eq!(r.json()["state"], "running");
    let starts = calls(&c)
        .iter()
        .filter(|call| call["call"] == "start" && call["resume"] == as_id)
        .count();
    assert_eq!(starts, 1);
    let r = send(&c, "POST", &path(MISSING, "resume"), Some("{}"));
    assert_error(&r, 404, "SESSION_NOT_FOUND", "Session not found.");
    let r = send(&c, "POST", &path(&id, "resume"), Some("[]"));
    assert_error(&r, 400, "BAD_REQUEST", "The body must be a JSON object.");
    send(&c, "POST", &path(&id, "end"), Some("{}"));
    wait_ended(&c, &id);

    let credentials = c.home().join(".claude").join(".credentials.json");
    std::fs::remove_file(&credentials).unwrap();
    let r = send(&c, "POST", &path(&id, "resume"), Some("{}"));
    assert_eq!(r.status, 409, "{}", r.body);
    assert_eq!(r.code(), "AGENT_UNAVAILABLE");
    assert_eq!(
        r.json()["error"]["message"],
        list(&c)[0]["agentHint"],
        "{}",
        r.body
    );
    std::fs::write(&credentials, "").unwrap();

    write_script(&c, resumable_script(&[]));
    let r = send(&c, "POST", &path(&id, "resume"), Some("{}"));
    assert_error(
        &r,
        424,
        "AGENT_START_FAILED",
        "This session's history is no longer available.",
    );
    assert_eq!(state_of(&c, &id), "ended");

    let gone = c.dir.path().join("gone");
    std::fs::create_dir(&gone).unwrap();
    let body = create_body(&agent, &gone.display().to_string(), "hi");
    let r = send(&c, "POST", "/api/sessions", Some(&body));
    assert_eq!(r.status, 201, "{}", r.body);
    let other = r.json();
    let other_id = id_of(&other);
    write_script(&c, resumable_script(&[&other["agentSessionId"]]));
    send(&c, "POST", &path(&other_id, "end"), Some("{}"));
    wait_ended(&c, &other_id);
    wait_folder_looked_at(&c, &other_id);
    std::fs::remove_dir(&gone).unwrap();
    let r = send(&c, "POST", &path(&other_id, "resume"), Some("{}"));
    assert_error(
        &r,
        409,
        "CWD_NOT_FOUND",
        &format!(
            "{} doesn't exist or isn't a folder.",
            other["cwd"].as_str().unwrap()
        ),
    );
}

#[test]
fn chat_writes_need_sign_in_and_same_origin() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    let create = create_body(&agent, &work_text(&c), "hi");
    let writes = [
        ("POST", "/api/sessions".to_string(), create.as_str()),
        ("POST", path(MISSING, "prompts"), r#"{"text":"hi"}"#),
        ("POST", path(MISSING, "interrupt"), "{}"),
        ("POST", path(MISSING, "send-now"), "{}"),
        ("POST", path(MISSING, "background/t1/stop"), "{}"),
        (
            "POST",
            path(MISSING, "requests/g1-q1"),
            r#"{"optionId":"allow"}"#,
        ),
        ("PUT", path(MISSING, "model"), r#"{"model":"fast"}"#),
        ("PUT", path(MISSING, "mode"), r#"{"mode":"plan"}"#),
        ("POST", path(MISSING, "end"), "{}"),
        ("POST", path(MISSING, "resume"), "{}"),
        ("POST", path(MISSING, "commands"), r#"{"name":"compact"}"#),
        ("DELETE", path(MISSING, "queue/p1"), "{}"),
    ];
    for (method, path, body) in &writes {
        let r = c.req(method, path, &[JSON], Some(body));
        assert_eq!(r.status, 401, "{method} {path}: {}", r.body);
        assert_eq!(r.code(), "UNAUTHORIZED");

        let r = c.req(
            method,
            path,
            &[JSON, ("Origin", "http://evil.example")],
            Some(body),
        );
        assert_eq!(r.status, 403, "{method} {path}: {}", r.body);
        assert_eq!(r.code(), "CROSS_SITE");

        let r = c.req(method, path, &[("Authorization", &c.bearer())], Some(body));
        assert_eq!(r.status, 415, "{method} {path}: {}", r.body);
    }
    let names = call_names(&c);
    assert!(
        !names
            .iter()
            .any(|n| n == "start" || n == "prompt" || n == "command" || n == "send_now"),
        "{names:?}"
    );
    assert!(list(&c).is_empty());
}

#[test]
fn a_full_conversation_is_compacted_by_the_hub() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    let used = ev("usage", json!({"used": 50, "size": 100}));
    write_script(
        &c,
        live(
            json!({"agentSessionId": null}),
            on_prompt(json!([used, turn_done()])),
        ),
    );
    let half = json!({"threshold": 50}).to_string();
    let r = send(&c, "PUT", "/api/auto-compact", Some(&half));
    assert_eq!((r.status, r.json()["threshold"].as_i64()), (200, Some(50)));
    let id = id_of(&create(&c, &agent, "go"));
    let compacted = json!({"type": "compaction", "trigger": "hub"});
    wait_until("the compaction", || {
        let shown = items(&c, &id)["items"].as_array().unwrap().clone();
        shown.contains(&compacted)
    });
    assert!(!items(&c, &id).to_string().contains("/compact"));
}
