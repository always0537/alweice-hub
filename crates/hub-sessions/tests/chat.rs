//! The chat routes over real HTTP: starting a session, prompting, interrupting, answering,
//! switching, ending and resuming. Every agent runs on the script driver
//! (`Hooks::session_script`), never on a real CLI.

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

#[test]
fn create_without_a_first_message() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    let body = create_body(&agent, &work_text(&c), "  ");
    let r = send(&c, "POST", "/api/sessions", Some(&body));
    assert_eq!(r.status, 201, "{}", r.body);
    let session = r.json();
    assert_eq!(session["state"], "running");
    assert_eq!(session["title"], "");
    assert_eq!(list(&c).len(), 1);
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
    assert_error(&r, 424, "AGENT_START_FAILED", "Couldn't start the CLI: x");
    assert!(list(&c).is_empty());
}

fn path(id: &str, rest: &str) -> String {
    format!("/api/sessions/{id}/{rest}")
}

/// A session id no session has.
const MISSING: &str = "01JF9Q0000000000000000000";

/// The state of a session, as the list says.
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

/// Waits until git has answered for the session's working folder (its `folder` is no longer
/// `unknown`, or says why git could not be read). The core runs `git -C <folder>` as soon as a
/// session is put in a new folder, and on Windows a folder that is a running process's working
/// folder cannot be removed (os error 32) until that process ends.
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

/// How many calls named `name` the script driver logged for the agent's session `agent_session`.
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
fn prompt_a_session() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    let session = create(&c, &agent, "hi");
    let id = id_of(&session);
    let prompts = path(&id, "prompts");

    // While the first turn runs the agent would get this one as `add_prompt`, not `prompt`.
    wait_turn(&c, &id, false);
    let r = send(&c, "POST", &prompts, Some(r#"{"text":"more"}"#));
    assert_eq!(r.status, 202, "{}", r.body);
    assert_eq!(r.json(), json!({"queueId": "p2"}));
    wait_until("the second prompt", || {
        count(&c, "prompt", &session["agentSessionId"]) == 2
    });

    let r = send(&c, "POST", &prompts, Some("{}"));
    assert_error(&r, 400, "BAD_REQUEST", "\"text\" must be a string.");
    let r = send(&c, "POST", &prompts, Some("[]"));
    assert_error(&r, 400, "BAD_REQUEST", "The body must be a JSON object.");
    let r = send(&c, "POST", &prompts, Some(r#"{"text":"  "}"#));
    assert_error(&r, 400, "EMPTY_PROMPT", "Type a message first.");
    let r = send(
        &c,
        "POST",
        &path(MISSING, "prompts"),
        Some(r#"{"text":"more"}"#),
    );
    assert_error(&r, 404, "SESSION_NOT_FOUND", "Session not found.");

    let r = send(&c, "POST", &path(&id, "end"), Some("{}"));
    assert_eq!(r.status, 202, "{}", r.body);
    wait_ended(&c, &id);
    let r = send(&c, "POST", &prompts, Some(r#"{"text":"more"}"#));
    assert_error(&r, 409, "SESSION_ENDED", "This session has ended.");
}

#[test]
fn interrupt_a_session() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    // Turns that run until they are interrupted.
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

    // The agent refuses. A turn with no steps runs on and leaves nothing for the refusal to
    // wait behind (a reply comes after the steps before it).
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

    // Nothing to stop: not passed on to the agent.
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

/// A script whose turns run on and read no prompt given to them, unless made to; `rest` is
/// merged into `live`.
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

/// A session of `script` in its turn, with one prompt unread.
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
fn send_now_over_http() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    let post = |id: &str| send(&c, "POST", &path(id, "send-now"), Some("{}"));

    let (id, as_id) = with_unread(&c, &agent, unread_script(true, json!([]), json!({})));
    for body in [Some("[]"), None] {
        let r = send(&c, "POST", &path(&id, "send-now"), body);
        assert_error(&r, 400, "BAD_REQUEST", "The body must be a JSON object.");
    }
    assert_eq!(count(&c, "send_now", &as_id), 0);
    let r = post(&id);
    assert_eq!(r.status, 202, "{}", r.body);
    assert_eq!(r.json(), json!({}));
    assert_eq!(count(&c, "send_now", &as_id), 1);
    assert_eq!(items(&c, &id)["queued"], json!([]));

    let r = post(MISSING);
    assert_error(&r, 404, "SESSION_NOT_FOUND", "Session not found.");
    let r = send(&c, "POST", &path(&id, "end"), Some("{}"));
    assert_eq!(r.status, 202, "{}", r.body);
    wait_ended(&c, &id);
    assert_error(&post(&id), 409, "SESSION_ENDED", "This session has ended.");

    let (id, _) = with_unread(&c, &agent, unread_script(false, json!([]), json!({})));
    assert_error(
        &post(&id),
        409,
        "SEND_NOW_UNSUPPORTED",
        "This agent can't read messages at once.",
    );

    let steps = json!([{"type": "compact_started", "data": {"trigger": "auto"}}]);
    let (id, _) = with_unread(&c, &agent, unread_script(true, steps, json!({})));
    wait_until("the compaction", || {
        items(&c, &id)["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["type"] == "compaction")
    });
    assert_error(
        &post(&id),
        409,
        "COMPACTING",
        "The conversation is being compacted.",
    );

    let refusing = json!({
        "sendNow": {"reply": "reject", "message": "no"},
        "forceSendNow": {"reply": "reject", "message": "not now"},
    });
    let (id, _) = with_unread(&c, &agent, unread_script(true, json!([]), refusing));
    assert_error(&post(&id), 424, "AGENT_ERROR", "not now");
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

    // Going on until the session ends.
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

/// A piece of background work with every field, as a script step writes it.
fn background_item(id: &str, kind: &str, stoppable: bool) -> Value {
    json!({"id": id, "kind": kind, "description": format!("Run {id}"), "startedAt": 1,
           "stoppable": stoppable})
}

/// The task ids of the stops the script driver logged for the agent's session `agent_session`.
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

    // The task id is taken from the URL, decoded.
    let r = send(&c, "POST", &stop("a%20b"), Some("{}"));
    assert_eq!(r.status, 202, "{}", r.body);
    assert_eq!(stopped(&c, as_id), ["a", "a b"]);

    // Work that cannot be stopped, and work no longer listed: not passed on.
    let r = send(&c, "POST", &stop("s"), Some("{}"));
    assert_error(&r, 409, "TASK_NOT_STOPPABLE", "This work can't be stopped.");
    let r = send(&c, "POST", &stop("gone"), Some("{}"));
    assert_eq!(r.status, 202, "{}", r.body);
    assert_eq!(r.json(), json!({}));
    assert_eq!(stopped(&c, as_id), ["a", "a b"]);

    // The agent refuses.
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

/// The ids of the requests waiting in a session.
fn pending(c: &TestCore, id: &str) -> Vec<String> {
    items(c, id)["pending"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["requestId"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn answer_a_request() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    let mut rest = on_prompt(json!([request("q1")]));
    rest["answers"] = json!([{"steps": [request("q2")]}]);
    write_script(&c, live(json!({}), rest));
    let session = create(&c, &agent, "go");
    let id = id_of(&session);
    let answer = |request: &str, body: &str| {
        send(
            &c,
            "POST",
            &path(&id, &format!("requests/{request}")),
            Some(body),
        )
    };
    wait_until("the request", || pending(&c, &id) == ["g1-q1"]);

    let r = answer("g1-q1", r#"{"optionId":"allow"}"#);
    assert_eq!(r.status, 204, "{}", r.body);
    assert_eq!(r.body, "");
    let r = answer("g1-q1", r#"{"optionId":"allow"}"#);
    assert_error(&r, 409, "ALREADY_ANSWERED", "Already answered.");

    // The answer's rule asks again.
    wait_until("the second request", || pending(&c, &id) == ["g1-q2"]);
    let r = answer("g1-q2", r#"{"optionId":"nope"}"#);
    assert_error(
        &r,
        400,
        "BAD_ANSWER",
        "That answer isn't one of the options.",
    );
    let r = answer("g1-q2", r#"{"answers":{"0":["0"]}}"#);
    assert_error(
        &r,
        400,
        "BAD_ANSWER",
        "That answer isn't one of the options.",
    );
    let r = answer("g1-q2", r#"{"answers":"x"}"#);
    assert_error(
        &r,
        400,
        "BAD_REQUEST",
        "\"answers\" must be an object of string arrays.",
    );
    let r = answer("g1-q2", r#"{"answers":{"0":[0]}}"#);
    assert_error(
        &r,
        400,
        "BAD_REQUEST",
        "\"answers\" must be an object of string arrays.",
    );
    let r = answer("g1-q2", "{}");
    assert_error(&r, 400, "BAD_REQUEST", "\"optionId\" must be a string.");
    let r = answer("g1-q2", r#"{"optionId":1}"#);
    assert_error(&r, 400, "BAD_REQUEST", "\"optionId\" must be a string.");
    let r = answer("g1-q9", r#"{"optionId":"allow"}"#);
    assert_error(&r, 404, "REQUEST_NOT_FOUND", "Request not found.");
    let r = send(
        &c,
        "POST",
        &path(MISSING, "requests/g1-q2"),
        Some(r#"{"optionId":"allow"}"#),
    );
    assert_error(&r, 404, "SESSION_NOT_FOUND", "Session not found.");
    // Only the first answer reached the agent.
    assert_eq!(count(&c, "answer", &session["agentSessionId"]), 1);
    assert_eq!(pending(&c, &id), ["g1-q2"]);
}

/// The calls `add_prompt`, `answer` and `refuse` the agent got, in order.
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

    // The agent does not take the message: nothing is refused, and the card stays.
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
    // The message first, then the refusal.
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

    // Answered: not sent again.
    let r = reply("g1-q1", json!({"reply": "Why?"}));
    assert_error(&r, 409, "ALREADY_ANSWERED", "Already answered.");
    let r = reply("g1-q1", json!({"optionId": "allow"}));
    assert_error(&r, 409, "ALREADY_ANSWERED", "Already answered.");
    assert_eq!(told(&c).len(), before + 2);
}

#[test]
fn answer_a_question_in_own_words() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    let options = json!([{"id": "0", "label": "Red"}, {"id": "1", "label": "Blue"}]);
    let ask = ev(
        "request",
        json!({"requestId": "q1", "kind": "question", "title": "Colours", "body": null, "options": [],
               "questions": [
                   {"id": "0", "text": "One?", "options": options, "multi": false, "own": true},
                   {"id": "1", "text": "Many?", "options": options, "multi": true, "own": true},
                   {"id": "2", "text": "Fixed?", "options": options, "multi": false}]}),
    );
    write_script(&c, live(json!({}), on_prompt(json!([ask]))));
    let session = create(&c, &agent, "go");
    let id = id_of(&session);
    wait_until("the request", || pending(&c, &id) == ["g1-q1"]);
    let questions = items(&c, &id)["pending"][0]["questions"].clone();
    assert_eq!(questions[0]["own"], true);
    assert!(questions[2].get("own").is_none(), "{questions}");

    let answer = |body: Value| {
        let url = path(&id, "requests/g1-q1");
        send(&c, "POST", &url, Some(&body.to_string()))
    };
    for bad in [
        json!({"answers": {"0": ["0"], "1": ["0"], "2": ["0"]}, "own": {"0": "Purple"}}),
        json!({"answers": {"0": [], "1": ["0"], "2": ["0"]}, "own": {"0": "  "}}),
        json!({"answers": {"0": ["0"], "1": ["0"], "2": []}, "own": {"2": "Purple"}}),
    ] {
        assert_error(
            &answer(bad),
            400,
            "BAD_ANSWER",
            "That answer isn't one of the options.",
        );
    }
    let r = answer(json!({"answers": {"0": []}, "own": {"0": ["Purple"]}}));
    assert_error(
        &r,
        400,
        "BAD_REQUEST",
        "\"own\" must be an object of strings.",
    );

    let good =
        json!({"answers": {"0": [], "1": ["1"], "2": ["0"]}, "own": {"0": "Purple", "1": "Teal"}});
    let r = answer(good.clone());
    assert_eq!(r.status, 204, "{}", r.body);
    assert_eq!(told(&c).last().unwrap()["answer"], good);
    wait_until("the answer in the conversation", || {
        items(&c, &id)["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["type"] == "request" && i["label"] == "Purple; Blue, Teal; Red")
    });
}

#[test]
fn switch_model_mode_and_effort() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    let session = create(&c, &agent, "hi");
    let id = id_of(&session);
    for (key, route, [first, other], unknown_code, unknown_message) in [
        (
            "model",
            "setModel",
            ["default", "fast"],
            "UNKNOWN_MODEL",
            "Unknown model.",
        ),
        (
            "mode",
            "setMode",
            ["default", "plan"],
            "UNKNOWN_MODE",
            "Unknown mode.",
        ),
        (
            "effort",
            "setEffort",
            ["low", "high"],
            "UNKNOWN_EFFORT",
            "Unknown effort.",
        ),
    ] {
        assert_eq!(items(&c, &id)[key], first);
        let url = path(&id, key);
        let r = send(&c, "PUT", &url, Some(&json!({ key: other }).to_string()));
        assert_eq!(r.status, 200, "{key}: {}", r.body);
        assert_eq!(r.json(), json!({ key: other }));
        assert_eq!(items(&c, &id)[key], other);

        let r = send(&c, "PUT", &url, Some(&json!({ key: "nope" }).to_string()));
        assert_error(&r, 400, unknown_code, unknown_message);

        let mut script = live(json!({}), json!({}));
        script["live"][route] = json!({"reply": "reject", "message": "no"});
        write_script(&c, script);
        let r = send(&c, "PUT", &url, Some(&json!({ key: first }).to_string()));
        assert_error(&r, 424, "AGENT_REJECTED", "no");
        assert_eq!(items(&c, &id)[key], other);
        write_script(&c, live(json!({}), json!({})));

        let r = send(&c, "PUT", &url, Some("{}"));
        assert_error(
            &r,
            400,
            "BAD_REQUEST",
            &format!("\"{key}\" must be a string."),
        );
        let r = send(
            &c,
            "PUT",
            &path(MISSING, key),
            Some(&json!({ key: other }).to_string()),
        );
        assert_error(&r, 404, "SESSION_NOT_FOUND", "Session not found.");
    }

    let r = send(&c, "POST", &path(&id, "end"), Some("{}"));
    assert_eq!(r.status, 202, "{}", r.body);
    wait_ended(&c, &id);
    assert_eq!(items(&c, &id)["efforts"], Value::Null);
    for (key, value) in [("model", "fast"), ("mode", "plan"), ("effort", "high")] {
        let r = send(
            &c,
            "PUT",
            &path(&id, key),
            Some(&json!({ key: value }).to_string()),
        );
        assert_error(&r, 409, "SESSION_ENDED", "This session has ended.");
    }
}

#[test]
fn effort_switched_during_a_turn_reaches_every_window() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    // The turn goes on once the request is answered, after the switch.
    let mut rest = on_prompt(json!([request("q1")]));
    rest["answers"] = json!([{"steps": [turn_done()]}]);
    write_script(&c, live(json!({}), rest));
    let id = id_of(&create(&c, &agent, "hi"));
    wait_until("the request", || pending(&c, &id) == ["g1-q1"]);
    let mut windows = [common::connect(&c), common::connect(&c)];

    let body = json!({"effort": "high"}).to_string();
    let r = send(&c, "PUT", &path(&id, "effort"), Some(&body));
    assert_eq!(r.status, 200, "{}", r.body);
    let view = items(&c, &id);
    assert_eq!(view["turnRunning"], true);
    assert_eq!(pending(&c, &id), ["g1-q1"]);
    let body = json!({"optionId": "allow"}).to_string();
    let r = send(&c, "POST", &path(&id, "requests/g1-q1"), Some(&body));
    assert_eq!(r.status, 204, "{}", r.body);
    for window in &mut windows {
        let events = common::until(window, |e| e["type"] == "session.turn_ended");
        // The turn went on to its own end.
        assert_eq!(events.last().unwrap()["data"], json!({"reason": "done"}));
        let changed: Vec<&Value> = events
            .iter()
            .filter(|e| e["type"] == "session.effort_changed")
            .map(|e| &e["data"])
            .collect();
        assert_eq!(changed, [&json!({"efforts": efforts(), "effort": "high"})]);
    }
    let view = items(&c, &id);
    assert_eq!(view["effort"], "high");
    assert_eq!(view["efforts"], efforts());
    assert!(calls(&c).iter().all(|call| call["call"] != "interrupt"));
}

/// `live` with a new agent's id for every start, and `history` for the given agents' ids.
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

    // The agent signed out.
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

    // The history is gone.
    write_script(&c, resumable_script(&[]));
    let r = send(&c, "POST", &path(&id, "resume"), Some("{}"));
    assert_error(
        &r,
        424,
        "AGENT_START_FAILED",
        "This session's history is no longer available.",
    );
    assert_eq!(state_of(&c, &id), "ended");

    // The working folder is gone.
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
fn resume_takes_replaces() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    write_script(&c, resumable_script(&[]));
    let old = create(&c, &agent, "hi");
    let (id, as_id) = (id_of(&old), old["agentSessionId"].clone());
    let empty = id_of(&create(&c, &agent, ""));
    write_script(&c, resumable_script(&[&as_id]));
    send(&c, "POST", &path(&id, "end"), Some("{}"));
    wait_ended(&c, &id);

    let before = call_names(&c);
    for body in [r#"{"replaces":7}"#, r#"{"replaces":null}"#] {
        let r = send(&c, "POST", &path(&id, "resume"), Some(body));
        assert_error(&r, 400, "BAD_REQUEST", "\"replaces\" must be a string.");
    }
    assert_eq!(call_names(&c), before);
    assert_eq!(state_of(&c, &id), "ended");

    let r = send(&c, "POST", &path(&id, "resume"), Some("{}"));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["id"], id.as_str());
    let body = json!({ "replaces": empty }).to_string();
    let r = send(&c, "POST", &path(&id, "resume"), Some(&body));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["id"], id.as_str());
    assert_eq!(r.json()["state"], "running");
    wait_until("the empty session to go", || list(&c).len() == 1);
    assert_eq!(list(&c)[0]["id"], id.as_str());
}

#[test]
fn resume_with_replaces_needs_sign_in() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    write_script(&c, resumable_script(&[]));
    let old = create(&c, &agent, "hi");
    let id = id_of(&old);
    let empty = id_of(&create(&c, &agent, ""));
    write_script(&c, resumable_script(&[&old["agentSessionId"]]));
    send(&c, "POST", &path(&id, "end"), Some("{}"));
    wait_ended(&c, &id);

    let before = call_names(&c);
    let body = json!({ "replaces": empty }).to_string();
    let r = c.req("POST", &path(&id, "resume"), &[JSON], Some(&body));
    assert_eq!(r.status, 401, "{}", r.body);
    assert_eq!(r.code(), "UNAUTHORIZED");
    // Answered by the actor of the empty session: it still runs and takes commands.
    let r = send(&c, "POST", &path(&empty, "interrupt"), Some("{}"));
    assert_eq!(r.status, 202, "{}", r.body);
    assert_eq!(state_of(&c, &id), "ended");
    assert_eq!(state_of(&c, &empty), "running");
    assert_eq!(call_names(&c), before);
}

/// The ids in the `sessions` table.
fn rows(c: &TestCore) -> Vec<String> {
    let db = c.db();
    let mut stmt = db.prepare("SELECT id FROM sessions ORDER BY id").unwrap();
    stmt.query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

#[test]
fn deleting_live_sessions_ends_them() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    write_script(&c, live(json!({"agentSessionId": null}), json!({})));
    let session = create(&c, &agent, "hi");
    let id = id_of(&session);
    assert_eq!(state_of(&c, &id), "running");
    let r = send(&c, "DELETE", &format!("/api/sessions/{id}"), None);
    assert_eq!(r.status, 204, "{}", r.body);
    assert_eq!(count(&c, "close", &session["agentSessionId"]), 1);
    assert!(rows(&c).is_empty());

    let first = create(&c, &agent, "one");
    let second = create(&c, &agent, "two");
    assert_eq!(rows(&c).len(), 2);
    let r = send(&c, "DELETE", &format!("/api/agents/{agent}"), None);
    assert_eq!(r.status, 204, "{}", r.body);
    for s in [&first, &second] {
        assert_eq!(count(&c, "close", &s["agentSessionId"]), 1, "{s}");
    }
    assert!(rows(&c).is_empty());
    assert!(list(&c).is_empty());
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
    // Nothing got through.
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
fn commands_are_listed() {
    let c = core();
    let r = get(&c, "/api/commands");
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(
        r.json(),
        json!({"commands": [
            {
                "name": "compact",
                "args": "[instructions]",
                "description": "Summarize the conversation to free up context",
                "label": "Compact",
                "noun": "compaction",
                "cancellable": true,
                "runs": "agent",
            },
            {
                "name": "resume",
                "args": "[search]",
                "description": "Go back to an earlier conversation in this folder",
                "label": "Resume",
                "noun": "resume",
                "cancellable": false,
                "runs": "web",
            },
            {
                "name": "plugins",
                "args": "[search]",
                "description": "Choose this project's plugins",
                "label": "Plugins",
                "noun": "plugins",
                "cancellable": false,
                "runs": "web",
            },
            {
                "name": "reload",
                "args": "",
                "description": "Restart the agent so it uses changed settings",
                "label": "Reload",
                "noun": "reload",
                "cancellable": false,
                "runs": "web",
            },
        ]})
    );
    let r = c.get("/api/commands");
    assert_eq!(r.status, 401, "{}", r.body);
    assert_eq!(r.code(), "UNAUTHORIZED");
}

/// The Hub commands the script driver got for the agent's session, as logged.
fn commands_logged(c: &TestCore, agent_session: &Value) -> Vec<Value> {
    calls(c)
        .into_iter()
        .filter(|call| call["call"] == "command" && call["agentSessionId"] == *agent_session)
        .collect()
}

/// Whether the session shows the user's message `text`.
fn shows_user(c: &TestCore, id: &str, text: &str) -> bool {
    items(c, id)["items"]
        .as_array()
        .unwrap()
        .contains(&json!({"type": "user", "text": text}))
}

#[test]
fn run_a_command() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    let mut script = live(json!({}), json!({}));
    script["live"]["commands"] = json!([{"match": "hold", "steps": [delay(1_000_000)]}]);
    write_script(&c, script);
    let session = create(&c, &agent, "hi");
    let id = id_of(&session);
    let as_id = &session["agentSessionId"];
    let commands = path(&id, "commands");
    wait_turn(&c, &id, false);

    let r = send(
        &c,
        "POST",
        &commands,
        Some(r#"{"name":"compact","args":"keep x"}"#),
    );
    assert_eq!(r.status, 202, "{}", r.body);
    assert_eq!(r.json(), json!({"queueId": "p2"}));
    wait_turn(&c, &id, false);
    let logged = commands_logged(&c, as_id);
    assert_eq!(logged.len(), 1, "{logged:?}");
    assert_eq!(logged[0]["name"], "compact");
    assert_eq!(logged[0]["args"], "keep x");
    assert!(shows_user(&c, &id, "/compact keep x"));

    // No arguments, however given; arguments trimmed.
    let bodies = [
        (r#"{"name":"compact"}"#, Value::Null, "/compact"),
        (r#"{"name":"compact","args":null}"#, Value::Null, "/compact"),
        (
            r#"{"name":"compact","args":"   "}"#,
            Value::Null,
            "/compact",
        ),
        (
            r#"{"name":"compact","args":"  keep x  "}"#,
            json!("keep x"),
            "/compact keep x",
        ),
    ];
    for (n, (body, args, text)) in bodies.into_iter().enumerate() {
        let r = send(&c, "POST", &commands, Some(body));
        assert_eq!(r.status, 202, "{body}: {}", r.body);
        assert_eq!(
            r.json(),
            json!({"queueId": format!("p{}", n + 3)}),
            "{body}"
        );
        wait_turn(&c, &id, false);
        let logged = commands_logged(&c, as_id);
        assert_eq!(logged.len(), n + 2, "{body}: {logged:?}");
        assert_eq!(logged[n + 1]["args"], args, "{body}");
        assert!(shows_user(&c, &id, text), "{body}");
    }

    // `POST /prompts` is unchanged: `/compact` goes to the agent as typed.
    let r = send(
        &c,
        "POST",
        &path(&id, "prompts"),
        Some(r#"{"text":"/compact"}"#),
    );
    assert_eq!(r.status, 202, "{}", r.body);
    assert_eq!(r.json(), json!({"queueId": "p7"}));
    wait_until("the prompt", || count(&c, "prompt", as_id) == 2);
    let last = calls(&c).last().unwrap().clone();
    assert_eq!(last["call"], "prompt");
    assert_eq!(last["text"], "/compact");
    assert_eq!(commands_logged(&c, as_id).len(), 5);
    wait_turn(&c, &id, false);

    // Errors.
    let post = |body: &str| send(&c, "POST", &commands, Some(body));
    let r = post(r#"{"name":"plan"}"#);
    assert_error(&r, 400, "UNKNOWN_COMMAND", "Unknown command.");
    // On the list, but the web app's to run.
    let r = post(r#"{"name":"resume","args":"login"}"#);
    assert_error(&r, 400, "UNKNOWN_COMMAND", "Unknown command.");
    let r = send(
        &c,
        "POST",
        &path(MISSING, "commands"),
        Some(r#"{"name":"plan"}"#),
    );
    assert_error(&r, 400, "UNKNOWN_COMMAND", "Unknown command.");
    let r = post("{}");
    assert_error(&r, 400, "BAD_REQUEST", "\"name\" must be a string.");
    let r = post(r#"{"name":"compact","args":3}"#);
    assert_error(&r, 400, "BAD_REQUEST", "\"args\" must be a string.");
    let r = post("[]");
    assert_error(&r, 400, "BAD_REQUEST", "The body must be a JSON object.");
    assert_eq!(commands_logged(&c, as_id).len(), 5);

    // One compaction at a time.
    let r = post(r#"{"name":"compact","args":"hold"}"#);
    assert_eq!(r.status, 202, "{}", r.body);
    assert_eq!(r.json(), json!({"queueId": "p8"}));
    let r = post(r#"{"name":"compact"}"#);
    assert_error(
        &r,
        409,
        "COMMAND_PENDING",
        "A compaction is already queued or running",
    );
    assert_eq!(commands_logged(&c, as_id).len(), 6);

    let r = send(
        &c,
        "POST",
        &path(MISSING, "commands"),
        Some(r#"{"name":"compact"}"#),
    );
    assert_error(&r, 404, "SESSION_NOT_FOUND", "Session not found.");
    let r = send(&c, "POST", &path(&id, "end"), Some("{}"));
    assert_eq!(r.status, 202, "{}", r.body);
    wait_ended(&c, &id);
    let r = post(r#"{"name":"compact"}"#);
    assert_error(&r, 409, "SESSION_ENDED", "This session has ended.");
}

#[test]
fn cancel_a_queued_command() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    // Turns that run until the session ends.
    write_script(&c, live(json!({}), on_prompt(json!([delay(1_000_000)]))));
    let session = create(&c, &agent, "hi");
    let id = id_of(&session);
    let as_id = &session["agentSessionId"];
    wait_turn(&c, &id, true);
    let r = send(&c, "POST", &path(&id, "prompts"), Some(r#"{"text":"two"}"#));
    assert_eq!(r.json(), json!({"queueId": "p2"}));
    let r = send(
        &c,
        "POST",
        &path(&id, "commands"),
        Some(r#"{"name":"compact"}"#),
    );
    assert_eq!(r.json(), json!({"queueId": "p3"}));
    assert_eq!(
        items(&c, &id)["queued"],
        json!([
            {"queueId": "p2", "text": "two"},
            {"queueId": "p3", "text": "/compact", "command": {"name": "compact"}},
        ])
    );

    let r = send(&c, "DELETE", &path(&id, "queue/p3"), None);
    assert_eq!(r.status, 204, "{}", r.body);
    assert_eq!(r.body, "");
    assert_eq!(
        items(&c, &id)["queued"],
        json!([{"queueId": "p2", "text": "two"}])
    );
    let r = send(&c, "DELETE", &path(&id, "queue/p3"), None);
    assert_error(&r, 404, "NOT_QUEUED", "Not in the queue.");
    let r = send(&c, "DELETE", &path(&id, "queue/p2"), None);
    assert_error(&r, 409, "NOT_CANCELLABLE", "This can't be cancelled.");
    let r = send(&c, "DELETE", &path(MISSING, "queue/p2"), None);
    assert_error(&r, 404, "SESSION_NOT_FOUND", "Session not found.");

    let r = send(&c, "POST", &path(&id, "end"), Some("{}"));
    assert_eq!(r.status, 202, "{}", r.body);
    wait_ended(&c, &id);
    let r = send(&c, "DELETE", &path(&id, "queue/p2"), None);
    assert_error(&r, 409, "SESSION_ENDED", "This session has ended.");
    assert!(commands_logged(&c, as_id).is_empty());
}

#[test]
fn prompt_with_a_picture() {
    let c = core();
    let agent = add_agent(&c, None, "Work");
    let session = create(&c, &agent, "hi");
    let id = id_of(&session);
    let prompts = path(&id, "prompts");
    let bearer = c.bearer();
    let r = c.req(
        "PUT",
        "/api/attachments",
        &[("Authorization", &bearer), ("X-Alweice-Upload", "1")],
        Some("GIF89a"),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    let picture = r.json()["id"].clone();

    let body = json!({"text": "", "pictures": [picture]}).to_string();
    let r = send(&c, "POST", &prompts, Some(&body));
    assert_eq!(r.status, 202, "{}", r.body);
    assert_eq!(r.json(), json!({"queueId": "p2"}));
    wait_until("the picture in the conversation", || {
        let items = get(&c, &path(&id, "items")).json()["items"].clone();
        items
            .as_array()
            .unwrap()
            .iter()
            .any(|item| *item == json!({"type": "user", "text": "", "pictures": [picture]}))
    });

    for (pictures, status, code, message) in [
        (
            json!("x"),
            400,
            "BAD_REQUEST",
            "\"pictures\" must be a list of strings.",
        ),
        (
            json!(["x.png"]),
            400,
            "BAD_REQUEST",
            "\"pictures\" must be at most 5 different picture ids.",
        ),
        (
            json!([format!("{}.png", "0".repeat(64))]),
            409,
            "PICTURE_GONE",
            "A picture is no longer there. Add it again.",
        ),
    ] {
        let body = json!({"text": "hi", "pictures": pictures}).to_string();
        let r = send(&c, "POST", &prompts, Some(&body));
        assert_error(&r, status, code, message);
    }
}
