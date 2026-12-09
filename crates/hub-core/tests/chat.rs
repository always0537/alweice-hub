//! The chat routes over real HTTP: starting a session, prompting, interrupting, answering,
//! switching, ending and resuming. Every agent runs on the script driver
//! (`TestCore::session_script`), never on a real CLI.

#![cfg(feature = "test-hooks")]

mod common;

use common::live::*;
use serde_json::{Value, json};

fn keys(v: &Value) -> Vec<&str> {
    let mut keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort_unstable();
    keys
}

#[test]
fn list_has_seq_and_run() {
    let mut c = core();
    let r = get(&c, "/api/sessions");
    assert_eq!(r.status, 200, "{}", r.body);
    let first = r.json();
    assert_eq!(keys(&first), ["run", "seq", "sessions"]);
    assert_eq!(first["sessions"], json!([]));
    assert!(first["seq"].is_u64(), "{first}");
    let run = first["run"].as_str().unwrap().to_string();
    assert_eq!(run.len(), 26, "{run}");

    let agent = add_agent(&c, None, "Work");
    create(&c, &agent, "hi");
    let second = get(&c, "/api/sessions").json();
    assert_eq!(second["run"], run.as_str());
    assert!(second["seq"].as_u64().unwrap() > 0, "{second}");
    let session = &second["sessions"][0];
    for key in [
        "state",
        "exitReason",
        "resumable",
        "agentStatus",
        "agentHint",
    ] {
        assert!(session.get(key).is_some(), "{key}: {session}");
    }

    c.restart();
    let third = get(&c, "/api/sessions").json();
    let other = third["run"].as_str().unwrap();
    assert_eq!(other.len(), 26, "{other}");
    assert_ne!(other, run);
}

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

#[test]
fn create_errors() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    let off = add_agent(&c, Some("~/.claude-off"), "Off");
    let work = work_text(&c);
    let post = |body: &str| send(&c, "POST", "/api/sessions", Some(body));

    let r = post("[]");
    assert_error(&r, 400, "BAD_REQUEST", "The body must be a JSON object.");
    let r = post("not json");
    assert_error(&r, 400, "BAD_REQUEST", "The body must be a JSON object.");
    let r = post(&json!({"agentId": agent, "cwd": work}).to_string());
    assert_error(&r, 400, "BAD_REQUEST", "\"text\" must be a string.");
    let r = post(&json!({"cwd": work, "text": "hi"}).to_string());
    assert_error(&r, 400, "BAD_REQUEST", "\"agentId\" must be a string.");

    let r = post(&create_body("01JF9Q0000000000000000000", &work, "hi"));
    assert_error(&r, 404, "AGENT_NOT_FOUND", "Agent not found.");

    let r = post(&create_body(&off, &work, "hi"));
    let hint = get(&c, "/api/agents").json()["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == off.as_str())
        .unwrap()["hint"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(!hint.is_empty());
    assert_error(&r, 409, "AGENT_UNAVAILABLE", &hint);

    let r = post(&create_body(&agent, "relative", "hi"));
    assert_error(
        &r,
        400,
        "CWD_NOT_ABSOLUTE",
        "relative isn't an absolute path.",
    );
    let missing = common::live::work(&c).join("missing").display().to_string();
    let r = post(&create_body(&agent, &missing, "hi"));
    assert_error(
        &r,
        400,
        "CWD_NOT_FOUND",
        &format!("{missing} doesn't exist or isn't a folder."),
    );
    let r = post(&create_body(&agent, &work, "  "));
    assert_error(&r, 400, "EMPTY_PROMPT", "Type a message first.");

    let big = "x".repeat(70 * 1024);
    let r = post(&create_body(&agent, &work, &big));
    assert_eq!(r.status, 413, "{}", r.body);
    assert_eq!(r.code(), "PAYLOAD_TOO_LARGE");
    assert_eq!(r.header("content-type"), Some("application/json"));

    // Nothing was started so far.
    assert!(calls(&c).is_empty(), "{:?}", calls(&c));

    write_script(
        &c,
        live(
            json!({"error": {"kind": "spawn", "message": "x"}}),
            json!({}),
        ),
    );
    let r = post(&create_body(&agent, &work, "hi"));
    assert_error(&r, 502, "AGENT_START_FAILED", "Couldn't start the CLI: x");
    assert!(list(&c).is_empty());
}
