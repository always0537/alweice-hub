#![cfg(feature = "testing")]

mod common;

use common::JSON;
use common::TestCore;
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

fn unread_script(can_send_now: bool, steps: Value, rest: Value) -> Value {
    let mut script = live(
        json!({"agentSessionId": null, "canSendNow": can_send_now}),
        on_prompt(steps),
    );
    script["live"]["addPrompts"] = json!([{"read": "never"}]);
    for (key, value) in rest.as_object().unwrap() {
        script["live"][key] = value.clone();
    }
    script
}

fn with_unread(c: &TestCore, agent: &str, script: Value) -> (String, Value) {
    write_script(c, script);
    let session = create(c, agent, "hi");
    let id = id_of(&session);
    wait_turn(c, &id, true);
    let r = send(c, "POST", &path(&id, "prompts"), Some(r#"{"text":"more"}"#));
    assert_eq!(r.status, 202, "{}", r.body);
    (id, session["agentSessionId"].clone())
}

#[test]
fn items_tell_about_send_now() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    let told = |id: &str| {
        let view = items(&c, id);
        (view["sendingNow"].clone(), view["canSendNow"].clone())
    };
    let (id, _) = with_unread(&c, &agent, unread_script(false, json!([]), json!({})));
    assert_eq!(told(&id), (json!(false), json!(false)));

    let slow = json!({"sendNow": {"reply": "hang"}, "forceSendNow": {"reply": "hang"}});
    let (id, _) = with_unread(&c, &agent, unread_script(true, json!([]), slow));
    assert_eq!(told(&id), (json!(false), json!(true)));
    std::thread::scope(|s| {
        let pressed = s.spawn(|| send(&c, "POST", &path(&id, "send-now"), Some("{}")));
        wait_until("sending", || told(&id) == (json!(true), json!(true)));
        let r = send(&c, "POST", &path(&id, "end"), Some("{}"));
        assert_eq!(r.status, 202, "{}", r.body);
        assert_error(
            &pressed.join().unwrap(),
            409,
            "SESSION_ENDED",
            "This session has ended.",
        );
    });
    wait_ended(&c, &id);
    assert_eq!(told(&id), (json!(false), json!(false)));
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

fn pending(c: &TestCore, id: &str) -> Vec<String> {
    items(c, id)["pending"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["requestId"].as_str().unwrap().to_string())
        .collect()
}

fn told(c: &TestCore) -> Vec<Value> {
    calls(c)
        .into_iter()
        .filter(|v| ["add_prompt", "answer", "refuse"].contains(&v["call"].as_str().unwrap()))
        .collect()
}

#[test]
fn reply_to_a_request() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    write_script(&c, live(json!({}), on_prompt(json!([request("q1")]))));
    let session = create(&c, &agent, "go");
    let id = id_of(&session);
    let reply = |request: &str, body: Value| {
        let url = path(&id, &format!("requests/{request}"));
        send(&c, "POST", &url, Some(&body.to_string()))
    };
    wait_until("the request", || pending(&c, &id) == ["g1-q1"]);

    let r = reply("g1-q1", json!({"reply": " \n"}));
    assert_error(&r, 400, "EMPTY_PROMPT", "Type a message first.");
    let r = reply("g1-q1", json!({"reply": 1}));
    assert_error(&r, 400, "BAD_REQUEST", "\"reply\" must be a string.");
    let r = reply("g1-q1", json!({"reply": "x", "optionId": "allow"}));
    assert_error(
        &r,
        400,
        "BAD_REQUEST",
        "\"reply\" can't be sent together with an answer.",
    );
    let r = reply("g1-q9", json!({"reply": "Why?"}));
    assert_error(&r, 404, "REQUEST_NOT_FOUND", "Request not found.");
    assert_eq!(told(&c), Vec::<Value>::new());

    let mut rest = on_prompt(json!([]));
    rest["addPrompts"] = json!([{"error": {"kind": "rejected", "message": "busy"}}]);
    write_script(&c, live(json!({}), rest));
    let r = reply("g1-q1", json!({"reply": "Why?"}));
    assert_error(&r, 424, "AGENT_REJECTED", "busy");
    assert_eq!(pending(&c, &id), ["g1-q1"]);
    assert!(told(&c).iter().all(|v| v["call"] != "refuse"));

    write_script(&c, live(json!({}), json!({})));
    let before = told(&c).len();
    let r = reply("g1-q1", json!({"reply": " Why? "}));
    assert_eq!(r.status, 204, "{}", r.body);
    assert_eq!(r.body, "");
    let told_now = &told(&c)[before..];
    assert_eq!(told_now.len(), 2, "{told_now:?}");
    assert_eq!(told_now[0]["call"], "add_prompt");
    assert_eq!(told_now[0]["text"], " Why? ");
    assert_eq!(told_now[1]["call"], "refuse");
    assert_eq!(told_now[1]["requestId"], "q1");
    assert_eq!(told_now[1]["words"], " Why? ");

    wait_until("the message in the conversation", || {
        let items = items(&c, &id)["items"].as_array().unwrap().clone();
        let replied = items
            .iter()
            .position(|i| i["type"] == "request" && i["label"] == "Replied");
        let said = items
            .iter()
            .position(|i| i["type"] == "user" && i["text"] == " Why? " && i["sent"] != false);
        replied.is_some() && said.is_some()
    });
    assert_eq!(pending(&c, &id), Vec::<String>::new());

    let r = reply("g1-q1", json!({"reply": "Why?"}));
    assert_error(&r, 409, "ALREADY_ANSWERED", "Already answered.");
    let r = reply("g1-q1", json!({"optionId": "allow"}));
    assert_error(&r, 409, "ALREADY_ANSWERED", "Already answered.");
    assert_eq!(told(&c).len(), before + 2);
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
