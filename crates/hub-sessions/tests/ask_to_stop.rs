#![cfg(feature = "testing")]

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::TestCore;
use common::live::*;
use hub_agent_base::session::{Answer, split_mail};
use hub_base::testing::wait_until;
use hub_sessions::sessions::Sessions;
use serde_json::{Value, json};

fn sessions(c: &TestCore) -> Arc<Sessions> {
    c.state().sessions.clone()
}

fn start(c: &TestCore, agent: &str, text: &str) -> String {
    c.rt.block_on(sessions(c).create(agent, &work_text(c), text))
        .unwrap()
        .id
}

fn ask_to_stop(c: &TestCore) {
    c.rt.block_on(sessions(c).ask_to_stop());
}

fn go_on(c: &TestCore) {
    c.rt.block_on(sessions(c).go_on());
}

fn waiting(c: &TestCore) -> Value {
    json!(*sessions(c).waiting().borrow())
}

fn each_with_its_own_id(rest: Value) -> Value {
    live(json!({ "agentSessionId": null }), rest)
}

const STOP: &str = r#""event":"stop""#;
const SOON: Duration = Duration::from_millis(300);

fn core_that_waits(stopped_after: Duration) -> (TestCore, String) {
    let c = core_with(|c| c.hooks_mut().stopped_after = Some(stopped_after));
    write_script(&c, each_with_its_own_id(stoppable()));
    let agent = add_agent(&c, None, "Work");
    (c, agent)
}

fn stoppable() -> Value {
    json!({
        "prompts": [
            {"match": "#busy", "steps": [request("q1")]},
            {"steps": [turn_done()]},
        ],
        "answers": [
            {"match": "allow", "steps": [turn_done()]},
            {"steps": [ev("exited", json!({"reason": "gone"}))]},
        ],
        "addPrompts": [
            {"match": STOP, "read": "turn", "steps": [turn_done()]},
            {},
        ],
    })
}

fn answer(c: &TestCore, id: &str, option: &str) {
    let answer = Answer::Option {
        option_id: option.into(),
    };
    let request = items(c, id)["pending"][0]["requestId"].clone();
    c.rt.block_on(sessions(c).answer(id, request.as_str().unwrap(), answer))
        .unwrap();
}

fn say(c: &TestCore, id: &str, text: &str) {
    c.rt.block_on(sessions(c).prompt(id, text, &[])).unwrap();
}

fn start_busy(c: &TestCore, agent: &str, text: &str) -> String {
    let id = start(c, agent, text);
    wait_until("its question", || {
        items(c, &id)["pending"][0]["requestId"].is_string()
    });
    id
}

fn told(c: &TestCore, id: &str) -> Vec<String> {
    let session = items(c, id)["session"]["agentSessionId"].clone();
    calls(c)
        .iter()
        .filter(|call| call["agentSessionId"] == session)
        .filter(|call| call["call"] == "prompt" || call["call"] == "add_prompt")
        .map(|call| {
            let text = call["text"].as_str().unwrap();
            match split_mail(text) {
                Some(mail) => match mail.hub {
                    Some(news) => json!(news)["event"].as_str().unwrap().to_string(),
                    None => mail.text,
                },
                None => text.to_string(),
            }
        })
        .collect()
}

fn wait_told(c: &TestCore, id: &str, want: &[&str]) {
    wait_until("what the agent was told", || {
        told(c, id).len() >= want.len()
    });
    assert_eq!(told(c, id), want);
}

fn waited_ids(c: &TestCore) -> Vec<String> {
    let id = |one: &Value| one["id"].as_str().unwrap().to_string();
    waiting(c).as_array().unwrap().iter().map(id).collect()
}

fn wait_for_ids(c: &TestCore, want: &[&str]) {
    wait_until("the sessions waited for", || waited_ids(c) == want);
}

#[test]
fn they_are_told_to_go_on() {
    let (c, agent) = core_that_waits(SOON);
    let [stopped, busy, stopped_by_user, ended] =
        ["#busy 1", "#busy 2", "#busy 3", "#busy 4"].map(|text| start_busy(&c, &agent, text));
    let all = sessions(&c);
    ask_to_stop(&c);
    for id in [&stopped, &busy, &stopped_by_user, &ended] {
        wait_until("the stop", || told(&c, id).len() == 2);
    }
    answer(&c, &stopped, "allow");
    c.rt.block_on(all.interrupt(&stopped_by_user)).unwrap();
    c.rt.block_on(all.end(&ended)).unwrap();
    wait_for_ids(&c, &[&busy]);

    go_on(&c);
    assert_eq!(waiting(&c), json!([]));
    wait_told(&c, &stopped, &["#busy 1", "stop", "not_updated"]);
    wait_told(&c, &busy, &["#busy 2", "stop", "not_updated"]);

    go_on(&c);
    say(&c, &stopped, "later");
    wait_told(&c, &stopped, &["#busy 1", "stop", "not_updated", "later"]);
    say(&c, &stopped_by_user, "later");
    wait_told(&c, &stopped_by_user, &["#busy 3", "stop", "later"]);
    wait_until("the end of the ended one", || {
        items(&c, &ended)["session"]["state"] == "ended"
    });
    assert_eq!(told(&c, &ended), ["#busy 4", "stop"]);
}
