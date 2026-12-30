#![cfg(feature = "testing")]

mod common;

use common::asking::{asking, last_started_calls_tool};
use common::live::*;
use common::team::*;
use common::{JSON, Resp, TestCore, browser, connect, sign_in, start_with, until};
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

    fn lead_answers(&self, id: &str, request: &str, given: Value) -> Resp {
        let mut body = given;
        body["requestId"] = json!(request);
        post(&self.c, id, "team/answer", &body)
    }

    fn worker_asking(&self, asked: Value) -> String {
        let mut rules = on_prompt(json!([asked]));
        rules["answers"] = json!([{"steps": [turn_done()]}]);
        rules["addPrompts"] = json!([{"read": "never"}]);
        write_script(&self.c, new_script(rules));
        self.asking_worker()
    }

    fn told_the_agent(&self, from: usize) -> Vec<Value> {
        let mut told = calls(&self.c).split_off(from);
        told.retain(|call| {
            let name = call["call"].as_str().unwrap();
            ["add_prompt", "answer", "refuse"].contains(&name)
        });
        told
    }

    fn closed_as(&self, id: &str) -> Value {
        let last = || {
            let items = items(&self.c, id)["items"].as_array().unwrap().clone();
            items.into_iter().rfind(|item| item["type"] == "request")
        };
        wait_until("the request to close", || last().is_some());
        let last = last().unwrap();
        json!([last["label"], last["by"]])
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
    write_script(&rig.c, new_script(on_prompt(json!([turn_done()]))));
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

    for given in [
        json!({"allow": true}),
        json!({"refuse": "No", "from": lead()}),
    ] {
        let refused = rig.lead_answers(&id, &request, given);
        let message = "Only the user can answer this.";
        assert_error(&refused, 409, "USER_ONLY", message);
    }
    assert_eq!(rig.asks(&id), asks);
    assert!(calls_named(&rig.c, "prompt").is_empty());

    answer(&rig.c, &id, &request, &json!({"optionId": "allow"}));
    assert_eq!(rig.asks(&id), json!([]));
}

fn lead() -> Value {
    peer("01LEADA", "Ship v1")
}

fn permission() -> Value {
    ev(
        "request",
        json!({"requestId": "q1", "kind": "permission", "title": "git push", "body": null,
               "options": [{"id": "always", "label": "Always", "role": "always"},
                           {"id": "once", "label": "Allow once", "role": "once"},
                           {"id": "deny", "label": "Deny"}]}),
    )
}

fn plan() -> Value {
    let mut plan = permission();
    plan["data"]["kind"] = json!("plan");
    plan
}

fn question() -> Value {
    let options = json!([{"id": "0", "label": "Red"}, {"id": "1", "label": "Blue"}]);
    ev(
        "request",
        json!({"requestId": "q1", "kind": "question", "title": "Colours", "body": null,
        "options": [], "questions": [
            {"id": "0", "text": "Which?", "options": options, "multi": false, "own": true}
        ]}),
    )
}

#[test]
fn the_lead_answers() {
    let rig = Rig::new();
    let id = rig.worker_asking(permission());
    let before = calls(&rig.c).len();
    ok(&rig.lead_answers(&id, "g1-q1", json!({"allow": true})));
    assert_eq!(rig.closed_as(&id), json!(["Lead allowed", "lead"]));
    let told = rig.told_the_agent(before);
    assert_eq!(told.len(), 1);
    assert_eq!(told[0]["answer"], json!({"optionId": "once"}));

    let id = rig.worker_asking(question());
    let before = calls(&rig.c).len();
    for bad in [json!({"allow": true}), json!({"answers": {"0": ["9"]}})] {
        let refused = rig.lead_answers(&id, "g1-q1", bad);
        let message = "That answer isn't one of the options.";
        assert_error(&refused, 400, "BAD_ANSWER", message);
    }
    ok(&rig.lead_answers(&id, "g1-q1", json!({"answers": {"0": ["1"]}})));
    assert_eq!(rig.closed_as(&id), json!(["Lead answered: Blue", "lead"]));
    let told = rig.told_the_agent(before);
    assert_eq!(told.len(), 1);
    assert_eq!(told[0]["answer"], json!({"answers": {"0": ["1"]}}));

    let id = rig.worker_asking(request("q1"));
    let before = calls(&rig.c).len();
    let refused = rig.lead_answers(&id, "g1-q1", json!({"allow": true}));
    let message = "That answer isn't one of the options.";
    assert_error(&refused, 400, "BAD_ANSWER", message);
    let several = json!({"allow": true, "refuse": ""});
    for bad in [json!({}), json!({"allow": false}), several] {
        let refused = rig.lead_answers(&id, "g1-q1", bad);
        let message = "Send one of \"allow\": true, \"answers\" and \"refuse\".";
        assert_error(&refused, 400, "BAD_REQUEST", message);
    }
    assert_eq!(requests(&rig.c, &id), ["g1-q1"]);
    assert!(rig.told_the_agent(before).is_empty());

    answer(&rig.c, &id, "g1-q1", &json!({"reply": "Not now"}));
    let told = rig.told_the_agent(before);
    assert_eq!(
        (&told[1]["call"], &told[1]["from"]),
        (&json!("refuse"), &json!("user"))
    );
    assert_eq!(rig.closed_as(&id), json!(["Replied", null]));

    let alone = quiet(&rig.c, &rig.agent);
    rig.ask(&alone, "g1-q1");
    let refused = rig.lead_answers(&alone, "g1-q1", json!({"allow": true}));
    let message = "This session is not a worker.";
    assert_error(&refused, 409, "NOT_A_WORKER", message);
}

#[test]
fn the_lead_refuses() {
    let rig = Rig::new();
    for asked in [permission(), plan(), question()] {
        let id = rig.worker_asking(asked.clone());
        let before = calls(&rig.c).len();
        let unsigned = rig.lead_answers(&id, "g1-q1", json!({"refuse": "Use a copy"}));
        let message =
            "\"from\" must have the strings \"session\", \"title\", \"agent\" and \"machine\".";
        assert_error(&unsigned, 400, "BAD_REQUEST", message);
        assert_eq!(requests(&rig.c, &id), ["g1-q1"]);
        assert!(rig.told_the_agent(before).is_empty());

        let refusal = json!({"refuse": "Use a copy", "from": lead()});
        ok(&rig.lead_answers(&id, "g1-q1", refusal));
        assert_eq!(rig.closed_as(&id), json!(["Lead denied", "lead"]));
        let told = rig.told_the_agent(before);
        assert_eq!(told.len(), 2, "{told:?}");
        let letter = told[0]["text"].as_str().unwrap();
        assert!(
            letter.contains("from your lead, which decides for the user"),
            "{letter}"
        );
        assert!(letter.ends_with("\n\nUse a copy"), "{letter}");
        let queued = &items(&rig.c, &id)["queued"][0]["mail"];
        assert_eq!(
            (&queued["kind"], &queued["from"]),
            (&json!("lead"), &lead())
        );
        assert_eq!(
            (&told[1]["call"], &told[1]["words"], &told[1]["from"]),
            (&json!("refuse"), &json!("Use a copy"), &json!("lead"))
        );
        assert_eq!(report(&rig.c, &id)["userSaid"], json!(["ask"]));

        let id = rig.worker_asking(asked);
        let before = calls(&rig.c).len();
        ok(&rig.lead_answers(&id, "g1-q1", json!({"refuse": " "})));
        assert_eq!(rig.closed_as(&id), json!(["Lead denied", "lead"]));
        let told = rig.told_the_agent(before);
        assert_eq!(told.len(), 1, "{told:?}");
        assert_eq!(
            (&told[0]["words"], &told[0]["from"]),
            (&json!(""), &json!("lead"))
        );
    }
}

#[test]
fn a_reason_the_agent_does_not_take_refuses_nothing() {
    let rig = Rig::new();
    let id = rig.worker_asking(permission());
    let mut rules = on_prompt(json!([]));
    rules["addPrompts"] = json!([{"error": {"kind": "rejected", "message": "busy"}}]);
    write_script(&rig.c, new_script(rules));
    let refusal = json!({"refuse": "Use a copy", "from": lead()});
    let refused = rig.lead_answers(&id, "g1-q1", refusal);
    assert_error(&refused, 424, "AGENT_REJECTED", "busy");
    assert_eq!(rig.asks(&id)[0]["to"], "lead");
    assert!(calls_named(&rig.c, "refuse").is_empty());
}

#[test]
fn the_first_answer_counts() {
    let rig = Rig::new();
    let refusal = json!({"refuse": "Use a copy", "from": lead()});
    let id = rig.worker_asking(permission());
    answer(&rig.c, &id, "g1-q1", &json!({"optionId": "once"}));
    let before = calls(&rig.c).len();
    for late in [json!({"allow": true}), refusal.clone()] {
        let refused = rig.lead_answers(&id, "g1-q1", late);
        assert_error(&refused, 409, "ALREADY_ANSWERED", "Already answered.");
    }
    assert!(rig.told_the_agent(before).is_empty());
    assert_eq!(rig.closed_as(&id), json!(["Allow once", null]));

    let id = rig.worker_asking(permission());
    ok(&rig.lead_answers(&id, "g1-q1", refusal));
    let before = calls(&rig.c).len();
    for late in [json!({"optionId": "once"}), json!({"reply": "Go on"})] {
        let refused = post(&rig.c, &id, "requests/g1-q1", &late);
        assert_error(&refused, 409, "ALREADY_ANSWERED", "Already answered.");
    }
    assert!(rig.told_the_agent(before).is_empty());
}

#[test]
fn what_the_lead_stops_is_read_already() {
    let rig = Rig::new();
    let c = &rig.c;
    write_script(
        c,
        new_script(prompt_rules(&[
            ("long", json!([])),
            ("", json!([turn_done()])),
        ])),
    );
    let id = rig.worker();
    let read_of = |no: i64| {
        let report = wait_report(c, &id, no);
        (
            report["read"].as_i64(),
            report["state"].clone(),
            report["userSaid"].clone(),
        )
    };
    tell(c, &id, "Go");
    assert_eq!(read_of(1), (Some(0), json!("done"), json!(["Go"])));
    tell(c, &id, "long");
    wait_busy(c, &id);
    assert_eq!(post(c, &id, "team/stop", &json!({})).status, 202);
    assert_eq!(read_of(2), (Some(2), json!("stopped"), json!([])));

    assert_eq!(post(c, &id, "team/stop", &json!({})).status, 202);
    tell(c, &id, "Go");
    assert_eq!(read_of(3), (Some(2), json!("done"), json!(["Go"])));

    tell(c, &id, "long");
    wait_busy(c, &id);
    assert_eq!(post(c, &id, "team/end", &json!({})).status, 202);
    wait_ended(c, &id);
    assert_eq!(read_of(4), (Some(4), json!("ended"), json!([])));

    let id = rig.worker();
    let read_of = |no: i64| {
        let report = wait_report(c, &id, no);
        (
            report["read"].as_i64(),
            report["state"].clone(),
            report["userSaid"].clone(),
        )
    };
    for (no, late_end, state) in [
        (1, turn_done(), "done"),
        (3, turn_failed("no network"), "failed"),
    ] {
        let mut rules = prompt_rules(&[("long", json!([]))]);
        rules["interrupt"] = json!({"endTurn": false, "steps": [late_end]});
        write_script(c, new_script(rules));
        tell(c, &id, "long");
        wait_busy(c, &id);
        assert_eq!(post(c, &id, "team/stop", &json!({})).status, 202);
        assert_eq!(read_of(no), (Some(no - 1), json!(state), json!(["long"])));
        ok(&post(c, &id, "team/read", &json!({ "no": no })));

        write_script(c, new_script(prompt_rules(&[("long", json!([]))])));
        tell(c, &id, "long");
        wait_busy(c, &id);
        rig.stop(&id);
        let by_user = read_of(no + 1);
        assert_eq!(by_user, (Some(no), json!("stopped"), json!(["long"])));
        ok(&post(c, &id, "team/read", &json!({ "no": no + 1 })));
    }
}

#[test]
fn only_with_the_token() {
    let rig = Rig::new();
    let c = &rig.c;
    let created = send(
        c,
        "POST",
        "/api/sessions",
        Some(&create_body(&rig.agent, &work_text(c), "")),
    );
    let id = created.json()["id"].as_str().unwrap().to_string();
    let cookie = sign_in(c);
    let mail = json!({"id": "m1", "mail": plain_mail("01W1", "x"), "wake": true, "start": false});
    let calls = [
        ("GET", "report", None),
        ("POST", "read", Some(json!({"no": 0}))),
        ("POST", "mail", Some(mail)),
        (
            "POST",
            "ask-user",
            Some(json!({"requestId": "g1-q1", "by": "lead"})),
        ),
        (
            "POST",
            "answer",
            Some(json!({"requestId": "g1-q1", "allow": true})),
        ),
        ("POST", "stop", Some(json!({}))),
        ("POST", "end", Some(json!({}))),
    ];
    for (method, what, body) in calls {
        let body = body.map(|body| body.to_string());
        let path = |id: &str| format!("/api/sessions/{id}/team/{what}");
        let r = browser(c, &cookie, method, &path(&id), body.as_deref());
        let message = "This action is only available from the command line.";
        assert_error(&r, 403, "TOKEN_REQUIRED", message);
        let bearer = c.bearer();
        let without_launch = [("Authorization", bearer.as_str()), JSON];
        let r = c.req(method, &path(&id), &without_launch, body.as_deref());
        let message = "This session was started by another Hub.";
        assert_error(&r, 409, "STARTED_ELSEWHERE", message);
        let r = c.req(method, &path(NOBODY), &without_launch, body.as_deref());
        assert_error(&r, 404, "SESSION_NOT_FOUND", "Session not found.");
    }
    assert_eq!(listed(c, &id)["state"], "running");
    assert_eq!(stored_mail(c, &id), Vec::<String>::new());
}

#[test]
fn a_stop_of_the_lead_before_is_not_the_new_ones() {
    let rig = Rig::new();
    let c = &rig.c;
    let mut rules = prompt_rules(&[("long", json!([]))]);
    rules["interrupt"] = json!({"endTurn": false});
    write_script(c, new_script(rules));
    let id = rig.worker();
    tell(c, &id, "long");
    wait_busy(c, &id);
    assert_eq!(post(c, &id, "team/stop", &json!({})).status, 202);
    rig.place(&id, &member("01LEADB", "Ship v2"));
    write_script(c, new_script(json!({})));
    rig.stop(&id);
    let report = wait_report(c, &id, 2);
    assert_eq!(
        (&report["state"], &report["read"]),
        (&json!("stopped"), &json!(1))
    );
}
