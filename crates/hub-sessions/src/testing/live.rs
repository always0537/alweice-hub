//! Sessions on the script driver: the script's `live` part, and what the tests ask a core about
//! its sessions.

use hub_base::testing::{Client, Resp, send};
use serde_json::{Value, json};

/// The agent's id of a new session (`live.start.agentSessionId`).
pub const AS: &str = "aaaaaaaa-0000-4000-8000-000000000001";

pub fn models() -> Value {
    json!([{"id": "default", "name": "Default"}, {"id": "fast", "name": "Fast"}])
}

pub fn modes() -> Value {
    json!([{"id": "default", "name": "Ask"}, {"id": "plan", "name": "Plan"}])
}

pub fn efforts() -> Value {
    json!([{"id": "low", "name": "Low"}, {"id": "high", "name": "High"}])
}

/// A script with a `live` part: `start` with models, modes and efforts and `start_extra` merged
/// in, and the rest of `live` from `rest`.
pub fn live(start_extra: Value, rest: Value) -> Value {
    let mut start = json!({
        "agentSessionId": AS,
        "models": models(), "model": "default",
        "modes": modes(), "mode": "default",
        "efforts": efforts(), "effort": "low",
    });
    for (k, v) in start_extra.as_object().unwrap() {
        start[k] = v.clone();
    }
    let mut live = json!({ "start": start });
    for (k, v) in rest.as_object().unwrap() {
        live[k] = v.clone();
    }
    json!({ "live": live })
}

/// The steps of every prompt.
pub fn on_prompt(steps: Value) -> Value {
    json!({ "prompts": [{ "steps": steps }] })
}

pub fn ev(kind: &str, data: Value) -> Value {
    json!({ "type": kind, "data": data })
}

pub fn delay(ms: u64) -> Value {
    json!({ "delayMs": ms })
}

/// A permission request with the options `allow` and `deny`.
pub fn request(id: &str) -> Value {
    ev(
        "request",
        json!({"requestId": id, "kind": "permission", "title": "Run cargo test", "body": null,
               "options": [{"id": "allow", "label": "Allow"}, {"id": "deny", "label": "Deny"}]}),
    )
}

pub fn turn_done() -> Value {
    ev("turn_ended", json!({"reason": "done"}))
}

pub fn get(c: &Client, path: &str) -> Resp {
    c.req("GET", path, &[("Authorization", &c.bearer())], None)
}

pub fn create_body(agent_id: &str, cwd: &str, text: &str) -> String {
    json!({ "agentId": agent_id, "cwd": cwd, "text": text }).to_string()
}

/// The sessions of `GET /api/sessions`.
pub fn list(c: &Client) -> Vec<Value> {
    let r = get(c, "/api/sessions");
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["sessions"].as_array().unwrap().clone()
}

/// `GET /api/sessions/{id}/items`.
pub fn items(c: &Client, id: &str) -> Value {
    let r = get(c, &format!("/api/sessions/{id}/items"));
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()
}

/// Adds an agent of `kind`; `dir: None` is the kind's own folder. Returns its id.
pub fn add_agent(c: &Client, kind: &str, dir: Option<&str>, name: &str) -> String {
    let body = json!({ "kind": kind, "dir": dir, "name": name }).to_string();
    let r = send(c, "POST", "/api/agents", Some(&body));
    assert_eq!(r.status, 201, "{}", r.body);
    r.json()["id"].as_str().unwrap().to_string()
}
