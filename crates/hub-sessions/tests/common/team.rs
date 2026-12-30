use hub_sessions::sessions::{Caller, Launch};
use serde_json::{Value, json};

use super::live::*;
use super::{JSON, Resp, TestCore};

pub const LAUNCH: &str = "x-alweice-launch";
pub const NOBODY: &str = "01JF9Q0000000000000000000";

pub fn team_core() -> (TestCore, String) {
    let c = core();
    write_script(&c, script());
    let agent = add_agent(&c, None, "Work");
    (c, agent)
}

pub fn script() -> Value {
    live(
        json!({"agentSessionId": null}),
        on_prompt(json!([turn_done()])),
    )
}

pub fn start(c: &TestCore, agent: &str) -> String {
    create(c, agent, "hi")["id"].as_str().unwrap().to_string()
}

pub fn team_path(id: &str) -> String {
    format!("/api/sessions/{id}/team")
}

pub fn lead_path(id: &str) -> String {
    format!("/api/sessions/{id}/team/lead")
}

pub fn put_with_launch(c: &TestCore, path: &str, launch: Option<&str>, body: &Value) -> Resp {
    let bearer = c.bearer();
    let mut headers = vec![("Authorization", bearer.as_str()), JSON];
    headers.extend(launch.map(|launch| (LAUNCH, launch)));
    c.req("PUT", path, &headers, Some(&body.to_string()))
}

pub fn put_lead(c: &TestCore, of: &str, lead: &Value) -> Resp {
    let body = json!({ "lead": lead }).to_string();
    send(c, "PUT", &lead_path(of), Some(&body))
}

pub fn ok(r: &Resp) -> Value {
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()
}

pub fn member(session: &str, title: &str) -> Value {
    json!({"session": session, "hub": "01HUBA", "title": title, "machine": "OFFICE-PC"})
}

pub fn listed(c: &TestCore, id: &str) -> Value {
    list(c)
        .into_iter()
        .find(|s| s["id"] == id)
        .unwrap_or_else(|| panic!("{id} is not listed"))
}

pub fn calls_named(c: &TestCore, name: &str) -> Vec<Value> {
    let mut calls = calls(c);
    calls.retain(|call| call["call"] == name);
    calls
}

pub fn new_script(rest: Value) -> Value {
    live(json!({"agentSessionId": null}), rest)
}

pub fn write_resumable(c: &TestCore, id: &str, mut script: Value) {
    let of_agent = listed(c, id)["agentSessionId"]
        .as_str()
        .unwrap()
        .to_string();
    script["history"][of_agent] = json!({"items": [], "title": "", "updatedAt": null});
    write_script(c, script);
}

pub fn prompt_rules(rules: &[(&str, Value)]) -> Value {
    let rules: Vec<Value> = rules
        .iter()
        .map(|(text, steps)| json!({"match": text, "steps": steps}))
        .collect();
    json!({ "prompts": rules })
}

pub fn said(text: &str) -> Value {
    ev("text", json!({"messageId": text, "delta": text}))
}

pub fn turn_failed(message: &str) -> Value {
    ev("turn_ended", json!({"reason": "error", "message": message}))
}

pub fn quiet(c: &TestCore, agent: &str) -> String {
    create(c, agent, "")["id"].as_str().unwrap().to_string()
}

pub fn worker(c: &TestCore, agent: &str) -> String {
    let id = quiet(c, agent);
    ok(&put_lead(c, &id, &member("01LEADA", "Ship v1")));
    id
}

pub fn post(c: &TestCore, id: &str, what: &str, body: &Value) -> Resp {
    let path = format!("/api/sessions/{id}/{what}");
    send(c, "POST", &path, Some(&body.to_string()))
}

pub fn tell(c: &TestCore, id: &str, text: &str) {
    let r = post(c, id, "prompts", &json!({ "text": text }));
    assert_eq!(r.status, 202, "{}", r.body);
}

pub fn end(c: &TestCore, id: &str) {
    let r = post(c, id, "end", &json!({}));
    assert_eq!(r.status, 202, "{}", r.body);
    wait_ended(c, id);
}

pub fn requests(c: &TestCore, id: &str) -> Vec<String> {
    let pending = items(c, id)["pending"].as_array().unwrap().clone();
    let ids = pending.iter().map(|request| &request["requestId"]);
    ids.map(|id| id.as_str().unwrap().to_string()).collect()
}

pub fn wait_request(c: &TestCore, id: &str) -> String {
    wait_until("the request", || !requests(c, id).is_empty());
    requests(c, id).remove(0)
}

pub fn answer(c: &TestCore, id: &str, request: &str, body: &Value) {
    let r = post(c, id, &format!("requests/{request}"), body);
    assert_eq!(r.status, 204, "{}", r.body);
}

pub fn peer(session: &str, title: &str) -> Value {
    json!({"session": session, "title": title, "agent": "Boss", "machine": "OFFICE-PC"})
}

pub fn launch_of(r: &Resp) -> Caller {
    let launch = r.header(LAUNCH).unwrap().split_once(':').unwrap().1;
    Caller::Elsewhere {
        launch: Some(Launch::from_header(launch)),
        tools: None,
    }
}

pub fn wait_ended(c: &TestCore, id: &str) {
    wait_until("the end", || listed(c, id)["state"] == "ended");
}

pub fn wait_busy(c: &TestCore, id: &str) {
    wait_until("the turn", || listed(c, id)["turnRunning"] == true);
}

pub fn resume(c: &TestCore, id: &str) {
    ok(&post(c, id, "resume", &json!({})));
}

pub fn report(c: &TestCore, id: &str) -> Value {
    let path = format!("/api/sessions/{id}/team/report");
    ok(&send(c, "GET", &path, None))
}

pub fn wait_report(c: &TestCore, id: &str, no: i64) -> Value {
    wait_until("the report", || listed(c, id)["report"]["no"] == no);
    report(c, id)
}
