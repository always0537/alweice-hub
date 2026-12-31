#![cfg(feature = "test-hooks")]

mod common;

use common::live::{delay, ev, items, turn_done, wait_until};
use common::messages::{Hub, hub_with_teams, id, open_worker};
use serde_json::{Value, json};

const ASKS: &str = r#""state":"asks""#;

fn asked(hub: &Hub, lead: &Value) -> Option<Value> {
    let mut given = hub.given(lead).into_iter();
    let (_, text) = given.find(|(_, text)| text.contains(ASKS))?;
    let line = text.lines().find_map(|line| line.strip_prefix("Report: "));
    serde_json::from_str(line.unwrap()).ok()
}

#[test]
fn the_lead_decides_and_the_worker_goes_on() {
    let (hub, lead) = hub_with_teams();
    let options = json!([{"id": "allow", "label": "Allow", "role": "once"},
                         {"id": "always", "label": "Always allow", "role": "always"}]);
    let push = json!({"requestId": "q1", "kind": "permission", "title": "git push",
                      "body": null, "options": options});
    let rules = json!({
        "prompts": [
            {"match": "PUBLISH IT", "steps": [ev("request", push)]},
            {"match": ASKS, "steps": [delay(1_000_000)]},
            {"steps": [turn_done()]},
        ],
        "answers": [{"steps": [turn_done()]}],
    });
    hub.script(json!({}), rules, &[]);
    let worker = open_worker(&hub, &lead, json!({"task": "PUBLISH IT"}));
    wait_until("the request to reach the lead", || {
        asked(&hub, &lead).is_some()
    });

    let asked = asked(&hub, &lead).unwrap();
    let args = json!({"worker": asked["from"]["session"], "decision": "allow",
                      "request": asked["report"]["request"]["requestId"]});
    let told = hub.tool(&lead, "answer_worker", args);
    assert_eq!(told, Ok("Lead allowed: git push".to_string()));

    wait_until("the worker to finish", || {
        hub.listed(&worker)["report"]["no"] == 1
    });
    assert_eq!(hub.listed(&worker)["asks"], json!([]));
    let items = items(&hub.c, id(&worker));
    let items = items["items"].as_array().unwrap();
    let request = items.iter().find(|item| item["type"] == "request");
    let request = request.expect("the request in the conversation");
    assert_eq!(
        (&request["label"], &request["by"]),
        (&json!("Lead allowed"), &json!("lead"))
    );
}
