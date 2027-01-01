use std::sync::Arc;

use hub_machines::messages::Sight;
use serde_json::json;

use super::*;
use crate::decisions::tests::{ask, request};
use crate::fake::{World, view};
use crate::reports::tests::{lead, worker};
use crate::sight::TeamSight;

const NOT_YOURS: &str = "That is not one of your workers.";

fn asking(id: &str, request: Value) -> Value {
    let mut worker = worker(id);
    let mut ask = ask("g1-q1", "lead", None);
    ask["request"] = request;
    worker["asks"] = json!([ask]);
    worker
}

fn question() -> Value {
    let options = |labels: [&str; 2]| json!([{"id": "0", "label": labels[0]}, {"id": "1", "label": labels[1]}]);
    json!({"requestId": "g1-q1", "kind": "question", "title": "Which one?", "body": null,
           "options": [],
           "questions": [
               {"id": "0", "text": "Color?", "options": options(["Red", "Blue"]), "multi": false},
               {"id": "1", "text": "Sizes?", "options": options(["S", "M"]), "multi": true}]})
}

fn plan() -> Value {
    json!({"requestId": "g1-q1", "kind": "plan", "title": "Plan", "body": "1. Test",
           "options": [{"id": "allow", "label": "Approve", "role": "once"}]})
}

async fn world(request: Value) -> World {
    let here = [
        lead(json!({})),
        view("M"),
        asking("W", request),
        worker("X"),
    ];
    World::known(&here, &[]).await
}

async fn answer(world: &World, by: &str, args: Value) -> Result<String, String> {
    let teams = world.teams();
    let sight = TeamSight(Arc::downgrade(&teams));
    let mut given = json!({"worker": "W", "request": "g1-q1"});
    for (key, value) in args.as_object().unwrap() {
        given[key] = value.clone();
    }
    match sight.call(by, "answer_worker", &given).await {
        Some(ToolOutcome::Ok(text)) => Ok(text),
        Some(ToolOutcome::Err(text)) => Err(text),
        other => panic!("{other:?}"),
    }
}

fn sent(world: &World) -> Vec<Value> {
    let calls = world.here.calls().into_iter();
    let answers = calls.map(|call| {
        let answer = call.strip_prefix("answer W g1-q1 ").expect("an answer");
        serde_json::from_str(answer).unwrap()
    });
    answers.collect()
}

fn refuse(reason: &str) -> Value {
    let from = json!({"session": "L", "title": "L", "agent": "Work", "machine": "OFFICE-PC"});
    json!({"Refuse": {"reason": reason, "from": from}})
}

#[tokio::test(start_paused = true)]
async fn each_answer_reaches_the_worker_and_says_what_was_decided() {
    let deny = json!({"decision": "deny"});
    let because = json!({"decision": "deny", "reason": "Not on Friday."});
    let picked = json!({"0": ["1"], "1": ["0", "1"]});
    let no_need = json!({"decision": "allow", "reason": "x".repeat(70_000)});
    for (request, args, said, answer) in [
        (
            request("g1-q1"),
            no_need,
            "Lead allowed: git push",
            json!("Allow"),
        ),
        (
            request("g1-q1"),
            deny.clone(),
            "Lead denied: git push",
            refuse(""),
        ),
        (
            request("g1-q1"),
            because.clone(),
            "Lead denied: git push",
            refuse("Not on Friday."),
        ),
        (
            plan(),
            json!({"decision": "allow"}),
            "Lead allowed: Plan",
            json!("Allow"),
        ),
        (
            plan(),
            because,
            "Lead denied: Plan",
            refuse("Not on Friday."),
        ),
        (
            question(),
            json!({"answers": picked}),
            "Lead answered: 1. Blue\n2. S, M",
            json!({"Answers": picked}),
        ),
        (question(), deny, "Lead denied: Which one?", refuse("")),
    ] {
        let world = world(request).await;
        assert_eq!(answer_of(&world, args).await, Ok(said.to_string()));
        assert_eq!(sent(&world), [answer]);
    }
}

async fn answer_of(world: &World, args: Value) -> Result<String, String> {
    answer(world, "L", args).await
}

#[tokio::test(start_paused = true)]
async fn an_answer_that_does_not_fit_is_not_sent() {
    let only_always = {
        let mut request = request("g1-q1");
        request["options"] = json!([{"id": "s", "label": "Always", "role": "always"},
                                    {"id": "x", "label": "Odd"}]);
        request
    };
    let allow = json!({"decision": "allow"});
    let pick = |answers: Value| json!({ "answers": answers });
    let both = json!({"decision": "allow", "answers": {"0": ["1"]}});
    let long = json!({"decision": "deny", "reason": "x".repeat(64 * 1024 + 1)});
    let too_long = "\"reason\" is too long (64 KB at most).";
    for (request, args, why) in [
        (only_always, allow.clone(), NOT_ONCE),
        (request("g1-q1"), both, ONE_OF_BOTH),
        (request("g1-q1"), json!({}), ONE_OF_BOTH),
        (
            request("g1-q1"),
            json!({"decision": "always"}),
            BAD_DECISION,
        ),
        (request("g1-q1"), long, too_long),
        (request("g1-q1"), pick(json!({"0": ["1"]})), NOT_A_QUESTION),
        (question(), allow, IS_A_QUESTION),
        (question(), pick(json!({"0": ["1"]})), BAD_ANSWERS),
        (
            question(),
            pick(json!({"0": ["9"], "1": ["0"]})),
            BAD_ANSWERS,
        ),
        (question(), pick(json!({"0": "Blue"})), BAD_ANSWERS),
        (
            question(),
            json!({"decision": "deny", "request": 1}),
            NO_REQUEST,
        ),
    ] {
        let world = world(request).await;
        assert_eq!(answer_of(&world, args).await, Err(why.to_string()));
        assert_eq!(world.here.calls(), Vec::<String>::new());
    }
}

#[tokio::test(start_paused = true)]
async fn only_the_lead_of_the_worker_answers() {
    let world = world(request("g1-q1")).await;
    for by in ["W", "X", "M", "?"] {
        let told = answer(&world, by, json!({"decision": "allow"})).await;
        assert_eq!(told, Err(NOT_YOURS.to_string()), "{by}");
    }
    assert_eq!(world.here.calls(), Vec::<String>::new());
}

#[tokio::test(start_paused = true)]
async fn what_the_workers_machine_says_is_told() {
    let answered = ActError::refused("ALREADY_ANSWERED", "Already answered.");
    let unknown = ActError::refused("REQUEST_NOT_FOUND", "Request not found.");
    for (id, error, why) in [
        ("g1-q1", answered.clone(), "Already answered."),
        ("g1-q8", answered, "Already answered."),
        ("g1-q9", unknown, "Request not found."),
        ("g1-q1", ActError::Unknown, MAY_BE_DECIDED),
    ] {
        let world = world(request("g1-q1")).await;
        world.here.fail(move |_| Some(error.clone()));
        let told = answer_of(&world, json!({"decision": "allow", "request": id})).await;
        assert_eq!(told, Err(why.to_string()));
    }
}

#[tokio::test(start_paused = true)]
async fn what_only_the_user_can_answer_stays_with_the_user() {
    let mut asking = asking("W", request("g1-q1"));
    asking["asks"][0]["to"] = json!("user");
    asking["asks"][0]["by"] = json!("hub");
    asking["asks"][0]["userOnly"] = json!(true);
    let world = World::known(&[lead(json!({})), asking], &[]).await;
    let told = answer_of(&world, json!({"decision": "allow"})).await;
    assert_eq!(told, Err("Only the user can answer this.".to_string()));
    assert_eq!(world.here.calls(), Vec::<String>::new());
}
