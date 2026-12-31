use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::LeadAnswer;
use crate::sessions::SessionError;
use crate::sessions::live::tests::{ev, on_prompt, request, turn_done};
use crate::sessions::tests::team::{Rig, mail_of, new_script, peer, wait_until};

impl Rig {
    async fn worker_asking(&self, asked: Value) -> String {
        let mut rules = on_prompt(json!([asked]));
        rules["answers"] = json!([{"steps": [turn_done()]}]);
        rules["addPrompts"] = json!([{"read": "never"}]);
        self.write_script(new_script(rules));
        self.asking_worker().await
    }

    async fn lead_answers(&self, id: &str, given: LeadAnswer) -> Result<(), SessionError> {
        self.sessions.answer_for_lead(id, "g1-q1", given).await
    }

    fn told_the_agent(&self, from: usize) -> Vec<Value> {
        let mut told = self.calls().split_off(from);
        told.retain(|call| {
            let name = call["call"].as_str().unwrap();
            ["add_prompt", "answer", "refuse"].contains(&name)
        });
        told
    }

    async fn closed_as(&self, id: &str) -> Value {
        let last = async || {
            let items = self.items(id).await["items"].as_array().unwrap().clone();
            items.into_iter().rfind(|item| item["type"] == "request")
        };
        wait_until("the request to close", async || last().await.is_some()).await;
        let last = last().await.unwrap();
        json!([last["label"], last["by"]])
    }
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

fn picks(option: &str) -> LeadAnswer {
    let answers = BTreeMap::from([("0".to_string(), vec![option.to_string()])]);
    LeadAnswer::Answers(answers)
}

fn use_a_copy() -> LeadAnswer {
    let from = peer("01LEADA", "Ship v1");
    let mail = json!({"kind": "lead", "from": from, "text": "Use a copy"});
    LeadAnswer::Refuse(Some(Box::new(mail_of(&mail))))
}

#[tokio::test(start_paused = true)]
async fn the_lead_allows_only_once() {
    let rig = Rig::new();
    let id = rig.worker_asking(permission()).await;
    let before = rig.calls().len();
    assert_eq!(rig.lead_answers(&id, LeadAnswer::Allow).await, Ok(()));
    let closed = rig.closed_as(&id).await;
    assert_eq!(closed, json!(["Lead allowed", "lead"]));
    let told = rig.told_the_agent(before);
    assert_eq!(told.len(), 1);
    assert_eq!(told[0]["answer"], json!({"optionId": "once"}));

    let id = rig.worker_asking(request("q1")).await;
    let before = rig.calls().len();
    let refused = rig.lead_answers(&id, LeadAnswer::Allow).await;
    assert_eq!(refused, Err(SessionError::BadAnswer));
    assert_eq!(rig.requests(&id).await, ["g1-q1"]);
    assert!(rig.told_the_agent(before).is_empty());

    let replied = rig.sessions.reply(&id, "g1-q1", "Not now").await;
    assert_eq!(replied, Ok(()));
    let told = rig.told_the_agent(before);
    assert_eq!(
        (&told[1]["call"], &told[1]["from"]),
        (&json!("refuse"), &json!("user"))
    );
    assert_eq!(rig.closed_as(&id).await, json!(["Replied", null]));
}

#[tokio::test(start_paused = true)]
async fn the_lead_answers_a_question() {
    let rig = Rig::new();
    let id = rig.worker_asking(question()).await;
    let before = rig.calls().len();
    for bad in [LeadAnswer::Allow, picks("9")] {
        let refused = rig.lead_answers(&id, bad).await;
        assert_eq!(refused, Err(SessionError::BadAnswer));
    }
    assert_eq!(rig.lead_answers(&id, picks("1")).await, Ok(()));
    let closed = rig.closed_as(&id).await;
    assert_eq!(closed, json!(["Lead answered: Blue", "lead"]));
    let told = rig.told_the_agent(before);
    assert_eq!(told.len(), 1);
    assert_eq!(told[0]["answer"], json!({"answers": {"0": ["1"]}}));
}

#[tokio::test(start_paused = true)]
async fn only_a_worker_has_a_lead_that_answers() {
    let rig = Rig::new();
    rig.write_script(new_script(on_prompt(json!([permission()]))));
    let alone = rig.quiet().await;
    rig.ask(&alone, "g1-q1").await;
    let refused = rig.lead_answers(&alone, LeadAnswer::Allow).await;
    assert_eq!(refused, Err(SessionError::NotAWorker));
    assert_eq!(rig.requests(&alone).await, ["g1-q1"]);
}

#[tokio::test(start_paused = true)]
async fn the_lead_refuses() {
    let rig = Rig::new();
    for asked in [permission(), plan(), question()] {
        let id = rig.worker_asking(asked.clone()).await;
        let before = rig.calls().len();
        assert_eq!(rig.lead_answers(&id, use_a_copy()).await, Ok(()));
        assert_eq!(rig.closed_as(&id).await, json!(["Lead denied", "lead"]));
        let told = rig.told_the_agent(before);
        assert_eq!(told.len(), 2, "{told:?}");
        let letter = told[0]["text"].as_str().unwrap();
        assert!(
            letter.contains("from your lead, which decides for the user"),
            "{letter}"
        );
        assert!(letter.ends_with("\n\nUse a copy"), "{letter}");
        let queued = &rig.items(&id).await["queued"][0]["mail"];
        assert_eq!(
            (&queued["kind"], &queued["from"]),
            (&json!("lead"), &peer("01LEADA", "Ship v1"))
        );
        assert_eq!(
            (&told[1]["call"], &told[1]["words"], &told[1]["from"]),
            (&json!("refuse"), &json!("Use a copy"), &json!("lead"))
        );
        assert_eq!(rig.report(&id).await["userSaid"], json!(["ask"]));

        let id = rig.worker_asking(asked).await;
        let before = rig.calls().len();
        let without_a_word = LeadAnswer::Refuse(None);
        assert_eq!(rig.lead_answers(&id, without_a_word).await, Ok(()));
        assert_eq!(rig.closed_as(&id).await, json!(["Lead denied", "lead"]));
        let told = rig.told_the_agent(before);
        assert_eq!(told.len(), 1, "{told:?}");
        assert_eq!(
            (&told[0]["words"], &told[0]["from"]),
            (&json!(""), &json!("lead"))
        );
    }
}

#[tokio::test(start_paused = true)]
async fn a_reason_the_agent_does_not_take_refuses_nothing() {
    let rig = Rig::new();
    let id = rig.worker_asking(permission()).await;
    let mut rules = on_prompt(json!([]));
    rules["addPrompts"] = json!([{"error": {"kind": "rejected", "message": "busy"}}]);
    rig.write_script(new_script(rules));
    let refused = rig.lead_answers(&id, use_a_copy()).await;
    assert_eq!(refused, Err(SessionError::AgentRejected("busy".into())));
    assert_eq!(rig.asks(&id).await[0]["to"], "lead");
    assert!(rig.calls_named("refuse").is_empty());
}

#[tokio::test(start_paused = true)]
async fn the_first_answer_counts() {
    let rig = Rig::new();
    let answered = Err(SessionError::AlreadyAnswered);
    let id = rig.worker_asking(permission()).await;
    rig.answer(&id, "g1-q1", "once").await.unwrap();
    let before = rig.calls().len();
    for late in [LeadAnswer::Allow, use_a_copy()] {
        assert_eq!(rig.lead_answers(&id, late).await, answered);
    }
    assert!(rig.told_the_agent(before).is_empty());
    assert_eq!(rig.closed_as(&id).await, json!(["Allow once", null]));

    let id = rig.worker_asking(permission()).await;
    assert_eq!(rig.lead_answers(&id, use_a_copy()).await, Ok(()));
    let before = rig.calls().len();
    assert_eq!(rig.answer(&id, "g1-q1", "once").await, answered);
    let replied = rig.sessions.reply(&id, "g1-q1", "Go on").await;
    assert_eq!(replied, answered);
    assert!(rig.told_the_agent(before).is_empty());
}
