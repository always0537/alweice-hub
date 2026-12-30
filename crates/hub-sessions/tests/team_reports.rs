#![cfg(feature = "testing")]

mod common;

use common::asking::{asking_core, last_started_calls_tool};
use common::live::*;
use common::team::*;
use common::{START, TestCore, connect, until};
use hub_agent_base::session::Mail;
use serde_json::{Value, json};

fn exited(reason: &str) -> Value {
    ev("exited", json!({ "reason": reason }))
}

fn nearly_full() -> Value {
    let window = json!({"id": "5h", "label": "5h", "usedBp": 9600, "resetsAt": START + 3600});
    let extra = json!({"available": true, "spendingUntil": null});
    ev("quota", json!({"windows": [window], "extra": extra}))
}

fn stopping_script() -> Value {
    new_script(prompt_rules(&[
        ("fine", json!([said("All good"), turn_done()])),
        ("bad", json!([turn_failed("no network")])),
        (
            "later",
            json!([turn_done(), ev("reply_arrived", json!({}))]),
        ),
        ("long", json!([said("Working")])),
        ("crash", json!([exited("boom")])),
        ("all well, then gone", json!([turn_done(), exited("bang")])),
        ("fill", json!([nearly_full()])),
    ]))
}

fn reading_core() -> (TestCore, String) {
    let (c, agent) = team_core();
    write_script(&c, stopping_script());
    (c, agent)
}

fn assert_stop(c: &TestCore, id: &str, no: i64, state: &str, reason: Value) {
    let report = wait_report(c, id, no);
    assert_eq!(report["no"], no, "{report}");
    assert_eq!(
        (&report["state"], &report["reason"]),
        (&json!(state), &reason)
    );
}

#[test]
fn every_end_counts_once() {
    let (c, agent) = reading_core();
    let id = worker(&c, &agent);
    write_resumable(&c, &id, stopping_script());
    assert_eq!(report(&c, &id)["no"], 0);

    tell(&c, &id, "fine");
    assert_stop(&c, &id, 1, "done", Value::Null);
    tell(&c, &id, "bad");
    assert_stop(&c, &id, 2, "failed", json!("no network"));
    tell(&c, &id, "long");
    wait_busy(&c, &id);
    assert_eq!(post(&c, &id, "interrupt", &json!({})).status, 202);
    assert_stop(&c, &id, 3, "stopped", Value::Null);
    tell(&c, &id, "later");
    assert_stop(&c, &id, 5, "done", Value::Null);

    tell(&c, &id, "long");
    wait_busy(&c, &id);
    end(&c, &id);
    assert_stop(&c, &id, 6, "ended", Value::Null);
    resume(&c, &id);
    end(&c, &id);
    assert_stop(&c, &id, 7, "ended", Value::Null);

    resume(&c, &id);
    tell(&c, &id, "crash");
    wait_ended(&c, &id);
    assert_stop(&c, &id, 8, "failed", json!("boom"));
    resume(&c, &id);
    tell(&c, &id, "all well, then gone");
    wait_ended(&c, &id);
    assert_stop(&c, &id, 10, "failed", json!("bang"));

    resume(&c, &id);
    tell(&c, &id, "fill");
    wait_ended(&c, &id);
    assert_stop(&c, &id, 11, "failed", json!("quota"));
    assert_eq!(
        listed(&c, &id)["exitReason"],
        "stopped before it uses extra usage"
    );
}

#[test]
fn a_worker_cut_off_by_a_restart_counts() {
    let (mut c, agent) = reading_core();
    let [running, ended, moved] = [(); 3].map(|()| worker(&c, &agent));
    end(&c, &ended);
    let ended_before = report(&c, &ended);
    end(&c, &moved);
    ok(&put_lead(&c, &moved, &member("01LEADB", "Ship v2")));
    let moved_before = report(&c, &moved);

    c.restart();
    assert_stop(&c, &running, 1, "ended", Value::Null);
    assert_eq!(report(&c, &ended), ended_before);
    assert_eq!(report(&c, &moved), moved_before);

    c.restart();
    assert_stop(&c, &running, 1, "ended", Value::Null);
}

#[test]
fn what_a_report_says() {
    let (c, agent) = reading_core();
    let id = worker(&c, &agent);
    let nothing = json!({
        "no": 0, "read": 0, "state": null, "reason": null, "background": 0,
        "reply": null, "userSaid": [],
    });
    assert_eq!(report(&c, &id), nothing);
    tell(&c, &id, "fine");
    wait_report(&c, &id, 1);
    tell(&c, &id, "long");
    wait_until("the reply", || report(&c, &id)["reply"] == "Working");
    end(&c, &id);
    assert_eq!(report(&c, &id)["reply"], Value::Null);

    let of_agent = listed(&c, &id)["agentSessionId"]
        .as_str()
        .unwrap()
        .to_string();
    let mut script = new_script(json!({}));
    script["history"][&of_agent] = json!({"items": [
        {"type": "assistant", "text": "First"},
        {"type": "assistant", "text": "Last"},
        {"type": "user", "text": "And now?"},
    ], "title": "", "updatedAt": null});
    write_script(&c, script);
    assert_eq!(report(&c, &id)["reply"], "Last");

    let work = json!({"id": "a", "kind": "shell", "description": "", "startedAt": null,
                      "stoppable": true});
    let steps = json!([
        said("Started it"),
        ev("background", json!({ "items": [work] })),
        turn_done(),
    ]);
    write_script(&c, new_script(on_prompt(steps)));
    let busy = worker(&c, &agent);
    tell(&c, &busy, "go");
    let told = wait_report(&c, &busy, 1);
    assert_eq!(
        (&told["background"], &told["state"]),
        (&json!(1), &json!("done"))
    );

    let alone = start(&c, &agent);
    wait_until("the work", || report(&c, &alone)["background"] == 1);
    let told = report(&c, &alone);
    assert_eq!(
        (&told["no"], &told["reply"]),
        (&json!(0), &json!("Started it"))
    );
    assert_eq!(listed(&c, &alone)["report"], Value::Null);
}

#[test]
fn reading_a_report() {
    let (c, agent) = reading_core();
    let id = worker(&c, &agent);
    for no in [1, 2] {
        tell(&c, &id, "fine");
        wait_report(&c, &id, no);
    }
    let mut socket = connect(&c);
    let read = |no: Value| post(&c, &id, "team/read", &json!({ "no": no }));
    let shown = || listed(&c, &id)["report"].clone();
    assert_eq!(ok(&read(json!(2))), json!({}));
    assert_eq!(shown(), json!({"no": 2, "read": 2}));
    let told = until(&mut socket, |e| e["data"]["report"]["read"] == 2);
    assert_eq!(told.last().unwrap()["type"], "session.patch");
    ok(&read(json!(1)));
    assert_eq!(shown(), json!({"no": 2, "read": 2}));
    let message = "There is no report with that number yet.";
    assert_error(&read(json!(3)), 400, "BAD_REQUEST", message);
    for bad in [json!(-1), json!("2"), Value::Null] {
        assert_error(&read(bad), 400, "BAD_REQUEST", "\"no\" must be a number.");
    }
    assert_eq!(shown(), json!({"no": 2, "read": 2}));
}

#[test]
fn what_the_user_said_is_kept_until_read() {
    let (c, agent) = team_core();
    let asks = json!([request("q1")]);
    let rules = [("ask", asks), ("", json!([turn_done()]))];
    write_script(&c, new_script(prompt_rules(&rules)));
    let body = create_body(&agent, &work_text(&c), "");
    let created = send(&c, "POST", "/api/sessions", Some(&body));
    let id = created.json()["id"].as_str().unwrap().to_string();
    tell(&c, &id, "Before it was a worker");
    ok(&put_lead(&c, &id, &member("01LEADA", "Ship v1")));
    let said = || report(&c, &id)["userSaid"].clone();

    tell(&c, &id, "ask me first");
    let request = wait_request(&c, &id);
    answer(&c, &id, &request, &json!({"reply": "Skip the slow ones"}));
    let from = serde_json::from_value(peer("01OTHER", "Plan")).unwrap();
    let mail = Mail::new(from, "From another session");
    let sessions = &c.state().sessions;
    let (sent, _) =
        c.rt.block_on(sessions.deliver_as(&id, mail, launch_of(&created)));
    sent.unwrap();
    assert_eq!(said(), json!(["ask me first", "Skip the slow ones"]));

    assert_eq!(post(&c, &id, "interrupt", &json!({})).status, 202);
    let no = wait_report(&c, &id, 1)["no"].clone();
    tell(&c, &id, "Now the slow ones");
    ok(&post(&c, &id, "team/read", &json!({ "no": no })));
    assert_eq!(said(), json!(["Now the slow ones"]));

    let c = asking_core(new_script(on_prompt(json!([turn_done()]))));
    let agent = add_agent(&c, None, "Work");
    let id = worker(&c, &agent);
    last_started_calls_tool(&c);
    let request = wait_request(&c, &id);
    answer(&c, &id, &request, &json!({"optionId": "allow"}));
    wait_until("the message of the Hub", || {
        let told = calls_named(&c, "prompt");
        told.iter().any(|call| {
            let text = call["text"].as_str().unwrap();
            text.starts_with("[Alweice Hub] The user answered: allowed.")
        })
    });
    tell(&c, &id, "Go on");
    assert_eq!(report(&c, &id)["userSaid"], json!(["Go on"]));
}

#[test]
fn a_number_is_never_used_again() {
    let (c, agent) = team_core();
    let id = worker(&c, &agent);
    let mut used = vec![0];
    for no in [1, 2] {
        tell(&c, &id, "Go");
        used.push(wait_report(&c, &id, no)["no"].as_i64().unwrap());
    }
    let place = |lead: &Value| {
        ok(&put_lead(&c, &id, lead));
        report(&c, &id)
    };
    let fresh = |no: i64| {
        json!({
            "no": no, "read": no, "state": null, "reason": null, "background": 0,
            "reply": null, "userSaid": [],
        })
    };
    let (one, two) = (member("01LEADA", "Ship v1"), member("01LEADB", "Ship v2"));
    let moved = place(&two);
    assert_eq!(moved, fresh(3));
    used.push(3);
    assert_eq!(place(&member("01LEADB", "Ship v2, renamed")), moved);
    assert_eq!(place(&Value::Null)["no"], 0);
    let back = place(&two);
    assert_eq!(back, fresh(4));
    used.push(4);

    tell(&c, &id, "Go");
    let stopped = wait_report(&c, &id, 5);
    assert_eq!(
        (&stopped["read"], &stopped["state"]),
        (&json!(4), &json!("done"))
    );
    used.push(5);
    end(&c, &id);
    used.push(wait_report(&c, &id, 6)["no"].as_i64().unwrap());
    let place = |lead: &Value| {
        ok(&put_lead(&c, &id, lead));
        listed(&c, &id)["report"]["no"].as_i64()
    };
    used.extend(place(&one));
    assert_eq!(place(&Value::Null), None);
    used.extend(place(&one));
    assert_eq!(used, [0, 1, 2, 3, 4, 5, 6, 7, 8]);
}
