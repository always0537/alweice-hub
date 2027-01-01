#![cfg(feature = "testing")]

mod common;

use std::fs;
use std::time::Duration;

use common::live::*;
use common::{Socket, TestCore, connect, until};
use hub_base::clock::Clock;
use serde_json::{Value, json};

const S1: &str = "8f1c2a4e-0000-4000-8000-000000000001";

fn turn_over(socket: &mut Socket, events: &mut Vec<Value>, from: usize) {
    if !events[from..]
        .iter()
        .any(|e| e["type"] == "session.turn_ended")
    {
        events.extend(until(socket, |e| e["type"] == "session.turn_ended"));
    }
}

fn of_type<'a>(events: &'a [Value], kind: &str) -> Vec<&'a Value> {
    events.iter().filter(|e| e["type"] == kind).collect()
}

fn quota_5h(used_bp: u64) -> Value {
    ev(
        "quota",
        json!({"windows": [{"id": "5h", "label": "5h", "usedBp": used_bp, "resetsAt": 1_796_979_600}]}),
    )
}

fn quota_script(agent_session_id: &str) -> Value {
    live(
        json!({ "agentSessionId": agent_session_id }),
        json!({"prompts": [
            {"match": "one", "steps": [quota_5h(2400), quota_5h(2400), turn_done()]},
            {"steps": [turn_done()]},
        ]}),
    )
}

fn main_5h(used_bp: u64) -> Value {
    json!({"groups": [{"id": "main", "label": null, "title": null, "windows": [
        {"id": "5h", "label": "5h", "usedBp": used_bp, "resetsAt": 1_796_979_600}
    ]}]})
}

fn quotas(c: &TestCore) -> Value {
    let r = get(c, "/api/quotas");
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()
}

fn entry(c: &TestCore, agent_id: &str) -> Option<Value> {
    quotas(c)["quotas"]
        .as_array()
        .unwrap()
        .iter()
        .find(|q| q["agentId"] == agent_id)
        .cloned()
}

fn core_log(c: &TestCore) -> String {
    fs::read_to_string(c.data_dir().join("logs").join("core.log")).unwrap_or_default()
}

fn prompt(c: &TestCore, session: &Value, text: &str) {
    let path = format!("/api/sessions/{}/prompts", session["id"].as_str().unwrap());
    let r = send(c, "POST", &path, Some(&json!({ "text": text }).to_string()));
    assert_eq!(r.status, 202, "{}", r.body);
}

#[test]
fn turn_quota_updates_the_agent() {
    let c = core_with(|c| write_script(c, quota_script(AS)));
    let agent = add_agent(&c, None, "work");
    let mut socket = connect(&c);

    let session = create(&c, &agent, "one");
    let mut events = until(&mut socket, |e| e["type"] == "agent.quota");
    let sent = events.last().unwrap().clone();
    assert_eq!(sent["session"], Value::Null, "{sent}");
    assert_eq!(sent["machine"], "local", "{sent}");
    let view = json!({"agentId": agent, "quota": main_5h(2400), "updatedAt": c.clock.now(),
                      "error": null});
    assert_eq!(sent["data"], view, "{sent}");
    let body = quotas(&c);
    assert_eq!(body["quotas"], json!([view]), "{body}");
    assert!(body["seq"].as_u64().unwrap() >= sent["seq"].as_u64().unwrap());
    turn_over(&mut socket, &mut events, 0);

    c.clock.advance(5);
    prompt(&c, &session, "one");
    let from = events.len();
    events.extend(until(&mut socket, |e| {
        e["type"] == "agent.quota" && e["data"]["updatedAt"] == c.clock.now()
    }));
    turn_over(&mut socket, &mut events, from);
    let sent = of_type(&events, "agent.quota");
    assert_eq!(sent.len(), 2, "{events:?}");
    assert_eq!(sent[1]["data"]["updatedAt"], json!(c.clock.now()));
    assert_eq!(sent[1]["data"]["quota"], main_5h(2400));
    assert!(of_type(&events, "session.quota").is_empty(), "{events:?}");
    assert!(
        !core_log(&c).lines().any(|l| l.contains(" INFO quota ")),
        "{}",
        core_log(&c)
    );
}

fn reset_of(c: &TestCore) -> i64 {
    c.clock.now() + 3600
}

fn nearly_full(c: &TestCore, used_bp: u64, available: bool) -> Value {
    ev(
        "quota",
        json!({"windows": [{"id": "5h", "label": "5h", "usedBp": used_bp, "resetsAt": reset_of(c)}],
               "extra": {"available": available, "spendingUntil": null}}),
    )
}

fn write_filling(c: &TestCore, agent_session_id: &str, used_bp: u64, available: bool) {
    let steps = json!([nearly_full(c, used_bp, available)]);
    write_script(
        c,
        live(
            json!({ "agentSessionId": agent_session_id }),
            json!({"prompts": [{"match": "fill", "steps": steps}, {"steps": [turn_done()]}]}),
        ),
    );
}

fn idle_and_filling(c: &TestCore, agent: &str) -> (Value, Value) {
    let idle = create(c, agent, "plain");
    write_filling(c, S1, 9600, true);
    (idle, create(c, agent, "fill"))
}

fn session_of(c: &TestCore, id: &Value) -> Value {
    let list = get(c, "/api/sessions").json();
    let sessions = list["sessions"].as_array().unwrap();
    sessions.iter().find(|s| s["id"] == *id).cloned().unwrap()
}

fn try_prompt(c: &TestCore, session: &Value, text: &str) -> (u16, String) {
    let path = format!("/api/sessions/{}/prompts", session["id"].as_str().unwrap());
    let r = send(c, "POST", &path, Some(&json!({ "text": text }).to_string()));
    (
        r.status,
        if r.status < 300 {
            String::new()
        } else {
            r.code()
        },
    )
}

#[test]
fn work_stops_before_extra_usage_until_the_user_lets_it_go_on() {
    let c = core_with(|c| write_filling(c, AS, 9600, true));
    let agent = add_agent(&c, None, "work");
    let (idle, busy) = idle_and_filling(&c, &agent);

    wait_until("the session to end", || {
        session_of(&c, &busy["id"])["state"] == "ended"
    });
    assert_eq!(
        session_of(&c, &busy["id"])["exitReason"],
        "stopped before it uses extra usage"
    );
    assert_eq!(session_of(&c, &idle["id"])["state"], "running");
    assert_eq!(
        entry(&c, &agent).unwrap()["paused"],
        json!({"until": reset_of(&c), "spending": false})
    );

    let refused = (409, "QUOTA_PAUSED".to_string());
    assert_eq!(try_prompt(&c, &idle, "plain"), refused);
    let folder = c.home().display().to_string();
    let body = json!({"agentId": agent, "cwd": folder, "text": "plain"}).to_string();
    let r = send(&c, "POST", "/api/sessions", Some(&body));
    assert_eq!((r.status, r.code()), refused);

    c.set_password(PASSWORD);
    let path = format!("/api/quotas/{agent}/allow-extra");
    let r = send(&c, "POST", &path, Some("{}"));
    assert_eq!((r.status, r.code().as_str()), (403, "BROWSER_ONLY"));
    let cookie = common::sign_in(&c);
    let origin = common::origin(&c);
    let headers = [
        ("Cookie", cookie.as_str()),
        ("Origin", &origin),
        common::JSON,
    ];
    let r = c.req("POST", &path, &headers, Some("{}"));
    assert_eq!(r.status, 204, "{}", r.body);
    assert_eq!(entry(&c, &agent).unwrap().get("paused"), None);
    assert_eq!(try_prompt(&c, &idle, "plain").0, 202);
    c.clock.advance(5);
    assert_eq!(try_prompt(&c, &idle, "fill").0, 202);
    wait_until("the window again", || {
        entry(&c, &agent).unwrap()["updatedAt"] == c.clock.now()
    });
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(session_of(&c, &idle["id"])["state"], "running");
}
