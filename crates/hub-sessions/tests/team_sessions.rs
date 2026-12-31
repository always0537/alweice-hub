#![cfg(feature = "testing")]

mod common;

use common::live::*;
use common::team::*;
use common::{Resp, TestCore, connect, until};
use serde_json::{Value, json};

const WORKERS: &str = "/api/team-sessions";

const TASK: &str = "Fix the failing tests\nAll of them";

fn new_worker(c: &TestCore, agent: &str) -> Value {
    let mut lead = member("01LEADA", "Ship v1");
    lead["agent"] = json!("Boss");
    json!({
        "id": ulid::Ulid::new().to_string(),
        "agentId": agent,
        "cwd": work_text(c),
        "lead": lead,
        "task": {
            "from": {"session": "01OTHER", "title": "Plan", "agent": "Helper", "machine": "dev-box"},
            "text": TASK,
        },
    })
}

fn post_worker(c: &TestCore, body: &Value) -> Resp {
    send(c, "POST", WORKERS, Some(&body.to_string()))
}

#[test]
fn a_worker_starts_with_its_task() {
    let (c, agent) = team_core();
    let mut socket = connect(&c);
    let r = post_worker(&c, &new_worker(&c, &agent));
    assert_eq!(r.status, 201, "{}", r.body);
    let view = r.json();
    let id = view["id"].as_str().unwrap();
    let lead = member("01LEADA", "Ship v1");
    let added = until(&mut socket, |e| e["type"] == "session.added");
    for shown in [&view, &added.last().unwrap()["data"], &listed(&c, id)] {
        assert_eq!(shown["lead"], lead);
        assert_eq!(shown["title"], "Fix the failing tests");
    }

    let given = calls_named(&c, "prompt")[0]["text"].take();
    let lines: Vec<&str> = given.as_str().unwrap().lines().collect();
    let opened_by =
        r#"Opened by: {"session":"01OTHER","title":"Plan","agent":"Helper","machine":"dev-box"}"#;
    let led_by =
        r#"Lead: {"session":"01LEADA","title":"Ship v1","agent":"Boss","machine":"OFFICE-PC"}"#;
    assert_eq!(&lines[1..3], [opened_by, led_by]);
    assert!(given.as_str().unwrap().ends_with(&format!("\n\n{TASK}")));

    let (of, launch) = r.header(LAUNCH).unwrap().split_once(':').unwrap();
    assert_eq!(of, id);
    let no_lead = json!({"lead": null});
    ok(&put_with_launch(&c, &lead_path(id), Some(launch), &no_lead));
}
