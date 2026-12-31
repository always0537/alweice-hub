use serde_json::{Value, json};

use super::*;
use crate::sessions::live::tests::{ev, exited, on_prompt, request, subscribe, turn_done};
use crate::sessions::tests::team::{
    Rig, mail_of, member, nearly_full, new_script, plain_mail, prompt_rules, said, turn_failed,
    until_event, wait_until,
};

fn kept(texts: &[&str], limit: usize) -> Vec<String> {
    let mut said = texts
        .iter()
        .map(|text| Said {
            after: 0,
            text: text.to_string(),
        })
        .collect();
    keep_newest(&mut said, limit);
    said.into_iter().map(|said| said.text).collect()
}

#[test]
fn the_oldest_words_go_first() {
    assert_eq!(kept(&["one", "two", "six"], 9), ["one", "two", "six"]);
    assert_eq!(kept(&["one", "two", "six"], 8), ["two", "six"]);
    assert_eq!(kept(&["seven", "two", "six"], 7), ["two", "six"]);
    assert_eq!(kept(&["one", "two", "seven"], 5), ["seven"]);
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
        ("crash", json!([exited(json!("boom"))])),
        (
            "all well, then gone",
            json!([turn_done(), exited(json!("bang"))]),
        ),
        ("fill", json!([nearly_full()])),
    ]))
}

fn reading_rig() -> Rig {
    let rig = Rig::new();
    rig.write_script(stopping_script());
    rig
}

async fn assert_stop(rig: &Rig, id: &str, no: i64, state: &str, reason: Value) {
    let report = rig.wait_report(id, no).await;
    assert_eq!(report["no"], no, "{report}");
    assert_eq!(
        (&report["state"], &report["reason"]),
        (&json!(state), &reason)
    );
}

#[tokio::test(start_paused = true)]
async fn every_end_counts_once() {
    let rig = reading_rig();
    let id = rig.worker().await;
    rig.write_resumable(&id, stopping_script()).await;
    assert_eq!(rig.report(&id).await["no"], 0);

    rig.tell(&id, "fine").await;
    assert_stop(&rig, &id, 1, "done", Value::Null).await;
    rig.tell(&id, "bad").await;
    assert_stop(&rig, &id, 2, "failed", json!("no network")).await;
    rig.tell(&id, "long").await;
    rig.wait_busy(&id).await;
    rig.stop(&id).await;
    assert_stop(&rig, &id, 3, "stopped", Value::Null).await;
    rig.tell(&id, "later").await;
    assert_stop(&rig, &id, 5, "done", Value::Null).await;

    rig.tell(&id, "long").await;
    rig.wait_busy(&id).await;
    rig.end(&id).await;
    assert_stop(&rig, &id, 6, "ended", Value::Null).await;
    rig.resume(&id).await;
    rig.end(&id).await;
    assert_stop(&rig, &id, 7, "ended", Value::Null).await;

    rig.resume(&id).await;
    rig.tell(&id, "crash").await;
    rig.wait_ended(&id).await;
    assert_stop(&rig, &id, 8, "failed", json!("boom")).await;
    rig.resume(&id).await;
    rig.tell(&id, "all well, then gone").await;
    rig.wait_ended(&id).await;
    assert_stop(&rig, &id, 10, "failed", json!("bang")).await;

    rig.resume(&id).await;
    rig.tell(&id, "fill").await;
    rig.wait_ended(&id).await;
    assert_stop(&rig, &id, 11, "failed", json!("quota")).await;
    assert_eq!(
        rig.listed(&id).await["exitReason"],
        "stopped before it uses extra usage"
    );
}

#[tokio::test(start_paused = true)]
async fn a_worker_cut_off_by_a_restart_counts() {
    let mut rig = reading_rig();
    let (running, ended) = (rig.worker().await, rig.worker().await);
    let moved = rig.worker().await;
    rig.end(&ended).await;
    let ended_before = rig.report(&ended).await;
    rig.end(&moved).await;
    let new_lead = member("01LEADB", "Ship v2");
    rig.put_lead(&moved, &new_lead).await.unwrap();
    let moved_before = rig.report(&moved).await;

    rig.restart().await;
    assert_stop(&rig, &running, 1, "ended", Value::Null).await;
    assert_eq!(rig.report(&ended).await, ended_before);
    assert_eq!(rig.report(&moved).await, moved_before);

    rig.restart().await;
    assert_stop(&rig, &running, 1, "ended", Value::Null).await;
}

#[tokio::test(start_paused = true)]
async fn what_a_report_says() {
    let rig = reading_rig();
    let id = rig.worker().await;
    let nothing = json!({
        "no": 0, "read": 0, "state": null, "reason": null, "background": 0,
        "reply": null, "userSaid": [],
    });
    assert_eq!(rig.report(&id).await, nothing);
    rig.tell(&id, "fine").await;
    rig.wait_report(&id, 1).await;
    rig.tell(&id, "long").await;
    wait_until("the reply", async || {
        rig.report(&id).await["reply"] == "Working"
    })
    .await;
    rig.end(&id).await;
    assert_eq!(rig.report(&id).await["reply"], Value::Null);

    let session = rig.listed(&id).await;
    let of_agent = session["agentSessionId"].as_str().unwrap();
    let mut script = new_script(json!({}));
    script["history"][of_agent] = json!({"items": [
        {"type": "assistant", "text": "First"},
        {"type": "assistant", "text": "Last"},
        {"type": "user", "text": "And now?"},
    ], "title": "", "updatedAt": null});
    rig.write_script(script);
    assert_eq!(rig.report(&id).await["reply"], "Last");

    let work = json!({"id": "a", "kind": "shell", "description": "", "startedAt": null,
                      "stoppable": true});
    let steps = json!([
        said("Started it"),
        ev("background", json!({ "items": [work] })),
        turn_done(),
    ]);
    rig.write_script(new_script(on_prompt(steps)));
    let busy = rig.worker().await;
    rig.tell(&busy, "go").await;
    let told = rig.wait_report(&busy, 1).await;
    assert_eq!(
        (&told["background"], &told["state"]),
        (&json!(1), &json!("done"))
    );

    let alone = rig.create("hi").await;
    wait_until("the work", async || {
        rig.report(&alone).await["background"] == 1
    })
    .await;
    let told = rig.report(&alone).await;
    assert_eq!(
        (&told["no"], &told["reply"]),
        (&json!(0), &json!("Started it"))
    );
    assert_eq!(rig.listed(&alone).await["report"], Value::Null);
}

#[tokio::test(start_paused = true)]
async fn reading_a_report() {
    let rig = reading_rig();
    let id = rig.worker().await;
    for no in [1, 2] {
        rig.tell(&id, "fine").await;
        rig.wait_report(&id, no).await;
    }
    let mut sub = subscribe(&rig.sessions).await;
    let both_read = json!({"no": 2, "read": 2});
    let shown = async || rig.listed(&id).await["report"].take();
    assert_eq!(rig.sessions.read_report(&id, 2).await, Ok(()));
    assert_eq!(shown().await, both_read);
    let told = until_event(&mut sub, |e| e["data"]["report"]["read"] == 2).await;
    assert_eq!(told.last().unwrap()["type"], "session.patch");
    assert_eq!(rig.sessions.read_report(&id, 1).await, Ok(()));
    assert_eq!(shown().await, both_read);
    let too_new = rig.sessions.read_report(&id, 3).await;
    assert_eq!(too_new, Err(SessionError::NoSuchReport));
    assert_eq!(shown().await, both_read);
}

#[tokio::test(start_paused = true)]
async fn what_the_user_said_is_kept_until_read() {
    let rig = Rig::new();
    let asks = json!([request("q1")]);
    let rules = [("ask", asks), ("", json!([turn_done()]))];
    rig.write_script(new_script(prompt_rules(&rules)));
    let id = rig.quiet().await;
    rig.tell(&id, "Before it was a worker").await;
    let lead = member("01LEADA", "Ship v1");
    rig.put_lead(&id, &lead).await.unwrap();
    let said = async || rig.report(&id).await["userSaid"].take();

    rig.tell(&id, "ask me first").await;
    let request = rig.wait_request(&id).await;
    let replied = rig.sessions.reply(&id, &request, "Skip the slow ones");
    replied.await.unwrap();
    let mail = mail_of(&plain_mail("01OTHER", "From another session"));
    rig.sessions.deliver(&id, mail).await.unwrap();
    assert_eq!(said().await, json!(["ask me first", "Skip the slow ones"]));

    rig.stop(&id).await;
    let no = rig.wait_report(&id, 1).await["no"].as_i64().unwrap();
    rig.tell(&id, "Now the slow ones").await;
    rig.sessions.read_report(&id, no).await.unwrap();
    assert_eq!(said().await, json!(["Now the slow ones"]));
}

#[tokio::test(start_paused = true)]
async fn what_the_hub_says_is_not_what_the_user_said() {
    let rig = Rig::new();
    let id = rig.worker().await;
    let request = rig.asked_by_the_hub(&id).await;
    rig.answer(&id, &request, "allow").await.unwrap();
    wait_until("the message of the Hub", async || {
        rig.calls_named("prompt").iter().any(|call| {
            let text = call["text"].as_str().unwrap();
            text.starts_with("[Alweice Hub] The user answered: allowed.")
        })
    })
    .await;
    rig.tell(&id, "Go on").await;
    assert_eq!(rig.report(&id).await["userSaid"], json!(["Go on"]));
}

#[tokio::test(start_paused = true)]
async fn a_number_is_never_used_again() {
    let rig = Rig::new();
    let id = rig.worker().await;
    let mut used = vec![0];
    for no in [1, 2] {
        rig.tell(&id, "Go").await;
        used.push(rig.wait_report(&id, no).await["no"].as_i64().unwrap());
    }
    let place = async |lead: &Value| {
        rig.put_lead(&id, lead).await.unwrap();
        rig.report(&id).await
    };
    let fresh = |no: i64| {
        json!({
            "no": no, "read": no, "state": null, "reason": null, "background": 0,
            "reply": null, "userSaid": [],
        })
    };
    let (one, two) = (member("01LEADA", "Ship v1"), member("01LEADB", "Ship v2"));
    let moved = place(&two).await;
    assert_eq!(moved, fresh(3));
    used.push(3);
    let renamed = member("01LEADB", "Ship v2, renamed");
    assert_eq!(place(&renamed).await, moved);
    assert_eq!(place(&Value::Null).await["no"], 0);
    let back = place(&two).await;
    assert_eq!(back, fresh(4));
    used.push(4);

    rig.tell(&id, "Go").await;
    let stopped = rig.wait_report(&id, 5).await;
    assert_eq!(
        (&stopped["read"], &stopped["state"]),
        (&json!(4), &json!("done"))
    );
    used.push(5);
    rig.end(&id).await;
    used.push(rig.wait_report(&id, 6).await["no"].as_i64().unwrap());
    let place = async |lead: &Value| {
        rig.put_lead(&id, lead).await.unwrap();
        rig.listed(&id).await["report"]["no"].as_i64()
    };
    used.extend(place(&one).await);
    assert_eq!(place(&Value::Null).await, None);
    used.extend(place(&one).await);
    assert_eq!(used, [0, 1, 2, 3, 4, 5, 6, 7, 8]);
}

async fn read_of(rig: &Rig, id: &str, no: i64) -> Value {
    let report = rig.wait_report(id, no).await;
    json!([report["read"], report["state"], report["userSaid"]])
}

#[tokio::test(start_paused = true)]
async fn what_the_lead_stops_is_read_already() {
    let rig = Rig::new();
    rig.write_script(new_script(prompt_rules(&[
        ("long", json!([])),
        ("", json!([turn_done()])),
    ])));
    let id = rig.worker().await;
    rig.tell(&id, "Go").await;
    assert_eq!(read_of(&rig, &id, 1).await, json!([0, "done", ["Go"]]));
    rig.tell(&id, "long").await;
    rig.wait_busy(&id).await;
    rig.sessions.stop_for_lead(&id).await.unwrap();
    assert_eq!(read_of(&rig, &id, 2).await, json!([2, "stopped", []]));

    rig.sessions.stop_for_lead(&id).await.unwrap();
    rig.tell(&id, "Go").await;
    assert_eq!(read_of(&rig, &id, 3).await, json!([2, "done", ["Go"]]));

    rig.tell(&id, "long").await;
    rig.wait_busy(&id).await;
    rig.sessions.end_for_lead(&id).await.unwrap();
    rig.wait_ended(&id).await;
    assert_eq!(read_of(&rig, &id, 4).await, json!([4, "ended", []]));
}

#[tokio::test(start_paused = true)]
async fn a_turn_that_ends_by_itself_is_not_read_by_the_leads_stop() {
    let rig = Rig::new();
    let id = rig.worker().await;
    for (no, late_end, state) in [
        (1, turn_done(), "done"),
        (3, turn_failed("no network"), "failed"),
    ] {
        let mut rules = prompt_rules(&[("long", json!([]))]);
        rules["interrupt"] = json!({"endTurn": false, "steps": [late_end]});
        rig.write_script(new_script(rules));
        rig.tell(&id, "long").await;
        rig.wait_busy(&id).await;
        rig.sessions.stop_for_lead(&id).await.unwrap();
        let late = read_of(&rig, &id, no).await;
        assert_eq!(late, json!([no - 1, state, ["long"]]));
        rig.sessions.read_report(&id, no).await.unwrap();

        rig.write_script(new_script(prompt_rules(&[("long", json!([]))])));
        rig.tell(&id, "long").await;
        rig.wait_busy(&id).await;
        rig.stop(&id).await;
        let by_user = read_of(&rig, &id, no + 1).await;
        assert_eq!(by_user, json!([no, "stopped", ["long"]]));
        rig.sessions.read_report(&id, no + 1).await.unwrap();
    }
}

#[tokio::test(start_paused = true)]
async fn a_stop_of_the_lead_before_is_not_the_new_ones() {
    let rig = Rig::new();
    let mut rules = prompt_rules(&[("long", json!([]))]);
    rules["interrupt"] = json!({"endTurn": false});
    rig.write_script(new_script(rules));
    let id = rig.worker().await;
    rig.tell(&id, "long").await;
    rig.wait_busy(&id).await;
    rig.sessions.stop_for_lead(&id).await.unwrap();
    let new_lead = member("01LEADB", "Ship v2");
    rig.put_lead(&id, &new_lead).await.unwrap();
    rig.write_script(new_script(json!({})));
    rig.stop(&id).await;
    let report = rig.wait_report(&id, 2).await;
    assert_eq!(
        (&report["state"], &report["read"]),
        (&json!("stopped"), &json!(1))
    );
}
