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

pub fn prompt_rules(rules: &[(&str, Value)]) -> Value {
    let rules: Vec<Value> = rules
        .iter()
        .map(|(text, steps)| json!({"match": text, "steps": steps}))
        .collect();
    json!({ "prompts": rules })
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

pub fn plain_mail(session: &str, text: &str) -> Value {
    json!({"from": peer(session, "Fix"), "text": text})
}

pub fn stored_mail(c: &TestCore, id: &str) -> Vec<String> {
    let db = c.db();
    let mut stmt = db
        .prepare("SELECT id FROM team_mail WHERE session = ?1 ORDER BY seq")
        .unwrap();
    let ids = stmt.query_map([id], |r| r.get(0)).unwrap();
    ids.map(Result::unwrap).collect()
}
