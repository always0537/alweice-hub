#![cfg(feature = "test-hooks")]

mod common;

use common::live::wait_until;
use common::messages::{Hub, hub_with, id};
use common::sign_in;
use serde_json::{Value, json};

const REPORT: &str = "[Alweice Hub] This is a report about one of your workers";

fn open_worker(hub: &Hub, lead: &Value, args: Value) -> Value {
    let told = hub.tool(lead, "create_worker", args).unwrap();
    let opened: Value = serde_json::from_str(told.lines().next().unwrap()).unwrap();
    hub.listed(&json!({ "id": opened["session"] }))
}

fn reports_given(hub: &Hub, lead: &Value) -> Vec<String> {
    let given = hub.given(lead).into_iter().map(|(_, text)| text);
    given.filter(|text| text.contains(REPORT)).collect()
}

fn hub_with_teams() -> (Hub, Value) {
    let hub = hub_with(|c| c.teams = Some(true));
    let default = json!({ "id": hub.agent }).to_string();
    let set = hub.page("PUT", "/api/agents/default", &default);
    assert_eq!(set.status, 200);
    let lead = hub.start("");
    (hub, lead)
}

#[test]
fn a_worker_and_its_report() {
    let (hub, lead) = hub_with_teams();
    let worker = open_worker(&hub, &lead, json!({"task": "Fix the tests"}));
    assert_eq!(worker["lead"]["session"], lead["id"]);
    assert_eq!(worker["cwd"], lead["cwd"]);
    let team = hub.listed(&lead)["team"].take();
    assert_eq!(team["hub"], worker["lead"]["hub"]);
    let (_, task) = hub.given(&worker).remove(0);
    let from = "[Alweice Hub] This is your task, given by the user's lead or one of its workers.";
    assert!(
        task.starts_with(from) && task.ends_with("\n\nFix the tests"),
        "{task}"
    );

    wait_until("the lead to read the report", || {
        hub.listed(&worker)["report"] == json!({"no": 1, "read": 1})
    });
    let reports = reports_given(&hub, &lead);
    assert_eq!(reports.len(), 1, "{reports:?}");
    assert!(reports[0].contains(id(&worker)), "{reports:?}");
    assert!(reports[0].contains(r#""state":"done""#), "{reports:?}");
}

#[test]
fn reports_survive_a_restart() {
    let (mut hub, lead) = hub_with_teams();
    let worker = open_worker(&hub, &lead, json!({"task": "A long task"}));
    hub.turn(&worker, true);
    hub.end(&lead);
    assert_eq!(hub.post(&worker, "end", "{}").status, 202);
    wait_until("the worker to end", || {
        hub.listed(&worker)["report"] == json!({"no": 1, "read": 0})
    });

    hub.c.restart();
    hub.cookie = sign_in(&hub.c);
    hub.script(json!({}), json!({}), &[&lead, &worker]);
    let kept = format!("{}:1:report", id(&worker));
    wait_until("the report to be kept for the lead", || {
        let count = "SELECT count(*) FROM team_mail WHERE id = ?1";
        let kept: i64 = hub.c.db().query_row(count, [&kept], |r| r.get(0)).unwrap();
        kept == 1
    });
    assert_eq!(hub.post(&lead, "resume", "{}").status, 200);
    let prompt = r#"{"text":"How is it going?"}"#;
    assert_eq!(hub.post(&lead, "prompts", prompt).status, 202);
    wait_until("the lead to read the report", || {
        hub.listed(&worker)["report"] == json!({"no": 1, "read": 1})
    });
    let reports = reports_given(&hub, &lead);
    assert_eq!(reports.len(), 1, "{reports:?}");
    assert!(reports[0].contains(id(&worker)), "{reports:?}");
    assert!(reports[0].ends_with("How is it going?"), "{reports:?}");
    assert_eq!(hub.listed(&worker)["state"], "ended");
}
