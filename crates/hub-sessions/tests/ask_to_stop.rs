#![cfg(feature = "testing")]

mod common;

use std::sync::Arc;

use common::TestCore;
use common::live::*;
use hub_agent_base::session::{Answer, HubCommand};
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

fn each_with_its_own_id(rest: Value) -> Value {
    live(json!({ "agentSessionId": null }), rest)
}

fn working(c: &TestCore) -> Value {
    json!(c.rt.block_on(sessions(c).still_working()))
}

fn background(kinds: &[&str]) -> Value {
    let item = |(n, kind): (usize, &&str)| json!({"id": format!("b{n}"), "kind": kind, "description": "x", "startedAt": null});
    let items: Vec<Value> = kinds.iter().enumerate().map(item).collect();
    ev("background", json!({ "items": items }))
}

fn wait_for_work(c: &TestCore, want: &Value) {
    wait_until("the work of the sessions", || working(c) == *want);
}

#[test]
fn who_still_works() {
    let c = core();
    write_script(
        &c,
        each_with_its_own_id(json!({
            "prompts": [
                {"match": "a turn", "steps": [delay(1_000_000)]},
                {"match": "a question", "steps": [request("q1")]},
                {"match": "a compaction", "steps": [
                    turn_done(),
                    ev("compact_started", json!({"trigger": "auto"})),
                ]},
                {"match": "a shell", "steps": [
                    background(&["shell", "scheduled"]),
                    turn_done(),
                ]},
                {"match": "idle", "steps": [turn_done()]},
            ],
            "answers": [{"steps": [turn_done()]}],
            "addPrompts": [{"read": "never"}],
            "commands": [{"error": {"kind": "exited"}}],
        })),
    );
    let agent = add_agent(&c, None, "Work");
    let row = |id: &str, title: &str, needs_you: bool, turn: bool, background: usize| {
        json!({"id": id, "title": title, "agent": "Work",
               "needsYou": needs_you, "turn": turn, "background": background})
    };

    let turn = start(&c, &agent, "a turn");
    let question = start(&c, &agent, "a question");
    let compaction = start(&c, &agent, "a compaction");
    let shell = start(&c, &agent, "a shell");
    let unread = start(&c, &agent, "a question, then unread");
    let queued = start(&c, &agent, "idle, then queued");
    let of_all = |unread_asks: bool| {
        json!([
            row(&turn, "a turn", false, true, 0),
            row(&question, "a question", true, true, 0),
            row(&compaction, "a compaction", false, true, 0),
            row(&shell, "a shell", false, false, 1),
            row(&unread, "a question, then unread", unread_asks, true, 0),
        ])
    };
    wait_for_work(&c, &of_all(true));

    let all = sessions(&c);
    let allow = Answer::Option {
        option_id: "allow".into(),
    };
    c.rt.block_on(async {
        all.prompt(&unread, "read this", &[]).await.unwrap();
        all.answer(&unread, "g1-q1", allow).await.unwrap();
    });
    wait_until("the end of its turn", || {
        items(&c, &unread)["turnRunning"] == false
    });
    wait_for_work(&c, &of_all(false));

    let compact = HubCommand::Compact { instruction: None };
    c.rt.block_on(all.command(&queued, compact)).unwrap();
    let mut with_queued = of_all(false);
    let last = row(&queued, "idle, then queued", false, true, 0);
    with_queued.as_array_mut().unwrap().push(last);
    assert_eq!(items(&c, &queued)["turnRunning"], false);
    wait_for_work(&c, &with_queued);
}

#[test]
fn idle_ones_are_not_waited_for() {
    let c = core();
    assert_eq!(working(&c), json!([]));
    write_script(
        &c,
        each_with_its_own_id(json!({"prompts": [
            {"match": "scheduled", "steps": [background(&["scheduled"]), turn_done()]},
            {"steps": [turn_done()]},
        ]})),
    );
    let agent = add_agent(&c, None, "Work");
    let scheduled = start(&c, &agent, "scheduled");
    start(&c, &agent, "idle");
    start(&c, &agent, "");
    wait_until("the schedule", || {
        items(&c, &scheduled)["session"]["background"][0]["kind"] == "scheduled"
    });
    wait_for_work(&c, &json!([]));
}
