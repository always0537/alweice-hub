#![cfg(feature = "testing")]

mod common;

use common::JSON;
use common::live::*;
use hub_agent_base::session::split_mail;
use hub_base::stop::StopReason;
use serde_json::{Value, json};

const LAUNCH: &str = "x-alweice-launch";

#[test]
fn a_session_goes_on_after_an_update() {
    let mut c = core();
    let work = json!({
        "prompts": [{"match": "#question", "steps": [request("q1")]}, {"steps": [turn_done()]}],
        "addPrompts": [{"read": "turn", "steps": [turn_done()]}],
    });
    write_script(&c, live(json!({}), work.clone()));
    let agent = add_agent(&c, None, "Work");
    let body = create_body(&agent, &work_text(&c), "#question");
    let created = send(&c, "POST", "/api/sessions", Some(&body));
    let (id, launch) = created.header(LAUNCH).unwrap().split_once(':').unwrap();
    wait_until("its question", || list(&c)[0]["state"] == "waiting");
    let say = |c: &common::TestCore, text: &str| {
        let bearer = c.bearer();
        let headers = [("Authorization", &*bearer), (LAUNCH, launch), JSON];
        let path = format!("/api/sessions/{id}/prompts");
        let body = json!({ "text": text }).to_string();
        c.req("POST", &path, &headers, Some(&body)).status
    };
    assert_eq!(say(&c, "read this"), 202);

    let sessions = c.state().sessions.clone();
    c.rt.block_on(sessions.shutdown(Some(StopReason::Update)));
    drop(sessions);
    let mut script = live(json!({}), work);
    script["history"] = json!({ AS: {"items": []} });
    write_script(&c, script);
    c.base_hooks_mut().version = Some("9.9.9".to_string());
    c.restart();

    let first = &list(&c)[0];
    assert_eq!(first["state"], "running");
    assert_eq!(first["owner"], created.json()["owner"]);
    let given = || -> Vec<Value> {
        let calls = calls(&c);
        let back = calls.iter().position(|call| call["resume"] == AS);
        calls[back.map_or(calls.len(), |back| back + 1)..].to_vec()
    };
    wait_until("the message and the news", || given().len() == 2);
    let given = given();
    assert_eq!(given[0]["text"], "read this");
    let news = split_mail(given[1]["text"].as_str().unwrap()).unwrap().hub;
    let updated =
        json!({"event": "updated", "version": "9.9.9", "schedules": false, "unanswered": true});
    assert_eq!(json!(news), updated);
    wait_until("the row to go", || {
        let rows = "SELECT COUNT(*) FROM session_returns";
        c.db().query_row(rows, [], |r| r.get::<_, i64>(0)).unwrap() == 0
    });
    assert_eq!(list(&c)[0]["returning"], false);
    assert_eq!(say(&c, "still here?"), 202);
}
