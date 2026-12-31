#![cfg(feature = "test-hooks")]

mod common;

use common::live::wait_until;
use common::messages::{Hub, hub_with};
use serde_json::{Value, json};

fn open_worker(hub: &Hub, lead: &Value, args: Value) -> Value {
    let told = hub.tool(lead, "create_worker", args).unwrap();
    let opened: Value = serde_json::from_str(told.lines().next().unwrap()).unwrap();
    hub.listed(&json!({ "id": opened["session"] }))
}

#[test]
fn a_worker_and_its_report() {
    let hub = hub_with(|c| c.teams = Some(true));
    let default = json!({ "id": hub.agent }).to_string();
    assert_eq!(hub.page("PUT", "/api/agents/default", &default).status, 200);
    let lead = hub.start("");

    let worker = open_worker(&hub, &lead, json!({"task": "Fix the tests"}));
    assert_eq!(worker["lead"]["session"], lead["id"]);
    assert_eq!(worker["cwd"], lead["cwd"]);
    let own = hub.listed(&lead)["team"].take();
    assert_eq!(own["hub"], worker["lead"]["hub"]);
    let (_, task) = hub.given(&worker).remove(0);
    let from = "[Alweice Hub] This is your task, given by the user's lead or one of its workers.";
    assert!(
        task.starts_with(from) && task.ends_with("\n\nFix the tests"),
        "{task}"
    );
    wait_until("the worker to stop", || {
        hub.listed(&worker)["report"]["no"] == 1
    });
}
