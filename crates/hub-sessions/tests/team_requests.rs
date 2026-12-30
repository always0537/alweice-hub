#![cfg(feature = "testing")]

mod common;

use common::asking::{asking, last_started_calls_tool};
use common::live::*;
use common::team::*;
use common::{Resp, TestCore, connect, start_with, until};
use hub_sessions::sessions::{Notice, NoticeKind};
use serde_json::{Value, json};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

struct Rig {
    c: TestCore,
    agent: String,
    notices: UnboundedReceiver<Notice>,
}

impl Rig {
    fn new() -> Rig {
        let (sender, notices) = unbounded_channel();
        let c = asking(start_with(Some(sender)), asking_script());
        let agent = add_agent(&c, None, "Work");
        Rig { c, agent, notices }
    }

    fn worker(&self) -> String {
        worker(&self.c, &self.agent)
    }

    fn asking_worker(&self) -> String {
        let id = self.worker();
        self.ask(&id, "g1-q1");
        id
    }

    fn ask(&self, id: &str, request: &str) {
        tell(&self.c, id, "ask");
        wait_until("the request", || requests(&self.c, id) == [request]);
    }

    fn asks(&self, id: &str) -> Value {
        listed(&self.c, id)["asks"].clone()
    }

    fn times_the_user_is_needed(&mut self, id: &str) -> usize {
        items(&self.c, id);
        let mut times = 0;
        while let Ok(notice) = self.notices.try_recv() {
            times += usize::from(notice.session == id && notice.kind == NoticeKind::NeedsYou);
        }
        times
    }

    fn hand(&self, id: &str, request: &str, by: &str, note: Value) -> Resp {
        let body = json!({"requestId": request, "by": by, "note": note});
        post(&self.c, id, "team/ask-user", &body)
    }

    fn place(&self, id: &str, lead: &Value) {
        ok(&put_lead(&self.c, id, lead));
    }

    fn stop(&self, id: &str) {
        assert_eq!(post(&self.c, id, "interrupt", &json!({})).status, 202);
        wait_until("the end of the turn", || {
            listed(&self.c, id)["turnRunning"] == false
        });
    }
}

fn asking_script() -> Value {
    let mut rules = prompt_rules(&[
        ("ask", json!([request("q1")])),
        ("end", json!([request("q1"), delay(100), turn_done()])),
        ("", json!([turn_done()])),
    ]);
    rules["answers"] = json!([{"steps": [turn_done()]}]);
    new_script(rules)
}

fn shown_request() -> Value {
    let mut shown = request("g1-q1")["data"].clone();
    shown
        .as_object_mut()
        .unwrap()
        .retain(|_, value| *value != Value::Null);
    shown["body"] = Value::Null;
    shown
}

fn ask_to_lead() -> Value {
    json!({
        "requestId": "g1-q1", "to": "lead", "by": null, "note": null,
        "request": shown_request(), "outcome": null,
    })
}

fn ask_to_user(by: &str, note: Value) -> Value {
    let mut ask = ask_to_lead();
    ask["to"] = json!("user");
    ask["by"] = json!(by);
    ask["note"] = note;
    ask
}

#[test]
fn a_workers_request_waits_for_its_lead() {
    let mut rig = Rig::new();
    let mut socket = connect(&rig.c);
    let mut patched = |asks: Value| {
        until(&mut socket, |e| {
            e["type"] == "session.patch" && e["data"]["asks"] == asks
        });
    };
    let id = rig.asking_worker();
    assert_eq!(rig.asks(&id), json!([ask_to_lead()]));
    patched(json!([ask_to_lead()]));
    answer(&rig.c, &id, "g1-q1", &json!({"optionId": "allow"}));
    patched(json!([]));
    assert_eq!(rig.asks(&id), json!([]));

    rig.ask(&id, "g1-q1");
    patched(json!([ask_to_lead()]));
    rig.stop(&id);
    patched(json!([]));
    tell(&rig.c, &id, "end");
    patched(json!([ask_to_lead()]));
    patched(json!([]));
    assert_eq!(rig.times_the_user_is_needed(&id), 0);
}

#[test]
fn a_session_without_a_lead_asks_as_before() {
    let mut rig = Rig::new();
    let id = quiet(&rig.c, &rig.agent);
    rig.ask(&id, "g1-q1");
    assert_eq!(rig.asks(&id), json!([]));
    assert_eq!(rig.times_the_user_is_needed(&id), 1);
}

#[test]
fn handing_a_request_to_the_user() {
    let mut rig = Rig::new();
    let id = rig.asking_worker();
    let note = json!("This deletes data. Is that OK?");
    ok(&rig.hand(&id, "g1-q1", "lead", note.clone()));
    let handed = ask_to_user("lead", note);
    assert_eq!(rig.asks(&id), json!([handed]));
    ok(&rig.hand(&id, "g1-q1", "hub", Value::Null));
    assert_eq!(rig.asks(&id), json!([handed]));
    assert_eq!(rig.times_the_user_is_needed(&id), 0);

    let missing = rig.hand(&id, "g1-q9", "lead", Value::Null);
    assert_error(&missing, 404, "REQUEST_NOT_FOUND", "Request not found.");
    let nobody = rig.hand(&id, "g1-q1", "me", Value::Null);
    let message = "\"by\" must be \"lead\" or \"hub\".";
    assert_error(&nobody, 400, "BAD_REQUEST", message);
    let lead = quiet(&rig.c, &rig.agent);
    rig.ask(&lead, "g1-q1");
    let refused = rig.hand(&lead, "g1-q1", "lead", Value::Null);
    let message = "This session is not a worker.";
    assert_error(&refused, 409, "NOT_A_WORKER", message);

    answer(&rig.c, &id, "g1-q1", &json!({"optionId": "allow"}));
    wait_until("the outcome", || rig.asks(&id)[0]["outcome"] != Value::Null);
    let outcome = json!({"label": "Allow", "by": "user"});
    assert_eq!(rig.asks(&id)[0]["outcome"], outcome);
    let late = rig.hand(&id, "g1-q1", "lead", Value::Null);
    assert_error(&late, 409, "ALREADY_ANSWERED", "Already answered.");
    end(&rig.c, &id);
    assert_eq!(rig.asks(&id), json!([]));

    let id = rig.asking_worker();
    ok(&rig.hand(&id, "g1-q1", "lead", Value::Null));
    rig.stop(&id);
    let outcome = json!({"label": null, "by": null});
    assert_eq!(rig.asks(&id)[0]["outcome"], outcome);

    let id = rig.asking_worker();
    ok(&rig.hand(&id, "g1-q1", "hub", Value::Null));
    assert_eq!(rig.asks(&id), json!([ask_to_user("hub", Value::Null)]));
    assert_eq!(rig.times_the_user_is_needed(&id), 1);
    answer(&rig.c, &id, "g1-q1", &json!({"optionId": "allow"}));
    wait_until("the ask to go", || rig.asks(&id) == json!([]));
}

#[test]
fn moving_changes_whom_it_waits_for() {
    let mut rig = Rig::new();
    let id = quiet(&rig.c, &rig.agent);
    rig.ask(&id, "g1-q1");
    assert_eq!(rig.times_the_user_is_needed(&id), 1);
    let (one, two) = (member("01LEADA", "Ship v1"), member("01LEADB", "Ship v2"));
    rig.place(&id, &one);
    assert_eq!(rig.asks(&id), json!([ask_to_lead()]));
    ok(&rig.hand(&id, "g1-q1", "lead", Value::Null));
    rig.place(&id, &one);
    assert_eq!(rig.asks(&id), json!([ask_to_user("lead", Value::Null)]));
    rig.place(&id, &two);
    assert_eq!(rig.asks(&id), json!([ask_to_lead()]));
    assert_eq!(rig.times_the_user_is_needed(&id), 0);
    rig.place(&id, &Value::Null);
    assert_eq!(rig.asks(&id), json!([]));
    assert_eq!(requests(&rig.c, &id), ["g1-q1"]);
    assert_eq!(rig.times_the_user_is_needed(&id), 1);
}

#[test]
fn only_the_user_answers_the_hub() {
    let mut rig = Rig::new();
    let id = rig.worker();
    last_started_calls_tool(&rig.c);
    let request = wait_request(&rig.c, &id);
    let asks = rig.asks(&id);
    let ask = &asks[0];
    assert_eq!(
        (&ask["to"], &ask["by"], &ask["userOnly"], &ask["requestId"]),
        (&json!("user"), &json!("hub"), &json!(true), &json!(request))
    );
    assert_eq!(rig.times_the_user_is_needed(&id), 1);

    ok(&rig.hand(&id, &request, "lead", json!("Please")));
    assert_eq!(rig.asks(&id), asks);
    rig.place(&id, &member("01LEADB", "Ship v2"));
    assert_eq!(rig.asks(&id), asks);
    rig.place(&id, &Value::Null);
    assert_eq!(rig.asks(&id), json!([]));
    rig.place(&id, &member("01LEADB", "Ship v2"));
    assert_eq!(rig.asks(&id), asks);
    assert_eq!(rig.times_the_user_is_needed(&id), 0);

    answer(&rig.c, &id, &request, &json!({"optionId": "allow"}));
    assert_eq!(rig.asks(&id), json!([]));
}
