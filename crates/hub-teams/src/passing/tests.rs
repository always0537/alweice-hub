use std::sync::Arc;

use hub_machines::messages::Sight;
use serde_json::json;

use super::*;
use crate::decisions::tests::ask;
use crate::fake::{THERE, World};
use crate::reports::tests::{lead, worker};
use crate::sight::TeamSight;

fn asking(ask: Value) -> Value {
    let mut worker = worker("W");
    worker["asks"] = json!([ask]);
    worker
}

async fn world(ask: Value) -> World {
    World::known(&[lead(json!({"title": "Ship"})), asking(ask)], &[]).await
}

async fn pass_on(world: &World, by: &str, note: Value) -> Result<String, String> {
    let teams = world.teams(true);
    let sight = TeamSight(Arc::downgrade(&teams));
    let args = json!({"worker": "W", "request": "g1-q1", "note": note});
    match sight.call(by, "ask_user", &args).await {
        Some(ToolOutcome::Ok(text)) => Ok(text),
        Some(ToolOutcome::Err(text)) => Err(text),
        other => panic!("{other:?}"),
    }
}

fn waiting() -> Value {
    ask("g1-q1", "lead", None)
}

fn notice(machine: Option<&str>) -> SessionNotice {
    SessionNotice {
        machine: machine.map(str::to_string),
        session: "L".to_string(),
        title: "Ship".to_string(),
        kind: NoticeKind::NeedsYou,
        by_user: false,
        again: false,
        quota_until: None,
    }
}

const PASSED_ON: &str = "ask_user W g1-q1 \"lead\" \"Is that OK?\"";

#[tokio::test(start_paused = true)]
async fn the_user_is_asked_in_the_name_of_the_lead() {
    let here = world(waiting()).await;
    let there = [lead(json!({"title": "Ship"})), asking(waiting())];
    let there = World::known(&[], &there).await;
    for (world, side, machine) in [
        (&here, &here.here, None),
        (&there, &there.there, Some(THERE)),
    ] {
        let told = pass_on(world, "L", json!("Is that OK?")).await;
        assert_eq!(told, Ok(ASKED.to_string()));
        assert_eq!(side.calls(), [PASSED_ON]);
        assert_eq!(world.notices.sent(), [notice(machine)]);
    }
}

#[tokio::test(start_paused = true)]
async fn the_user_is_not_asked_twice() {
    let mut only_the_users = ask("g1-q1", "user", Some("hub"));
    only_the_users["userOnly"] = json!(true);
    for (ask, said) in [
        (ask("g1-q1", "user", Some("hub")), ALREADY_ASKED),
        (ask("g1-q1", "user", Some("lead")), ALREADY_ASKED),
        (only_the_users, ONLY_THE_USERS),
    ] {
        let world = world(ask).await;
        assert_eq!(
            pass_on(&world, "L", Value::Null).await,
            Ok(said.to_string())
        );
        assert_eq!(world.here.calls(), Vec::<String>::new());
        assert_eq!(world.notices.sent(), []);
    }
}

#[tokio::test(start_paused = true)]
async fn a_request_that_was_not_passed_on_sends_no_notice() {
    let answered = ActError::refused("ALREADY_ANSWERED", "Already answered.");
    let not_yours = "That is not one of your workers.";
    let too_long = "\"note\" is too long (64 KB at most).";
    let long = json!("x".repeat(64 * 1024 + 1));
    for (by, note, error, why) in [
        ("L", Value::Null, answered, "Already answered."),
        ("L", Value::Null, ActError::Unknown, MAY_BE_DECIDED),
        ("L", long, ActError::Unknown, too_long),
        ("W", Value::Null, ActError::Unknown, not_yours),
    ] {
        let world = world(waiting()).await;
        world.here.fail(move |_| Some(error.clone()));
        assert_eq!(pass_on(&world, by, note).await, Err(why.to_string()));
        assert_eq!(world.notices.sent(), []);
    }
}

#[tokio::test(start_paused = true)]
async fn a_lost_answer_is_asked_for_again() {
    let world = world(waiting()).await;
    let mut calls = 0;
    world.here.fail(move |_| {
        calls += 1;
        (calls == 1).then_some(ActError::Unknown)
    });
    let told = pass_on(&world, "L", Value::Null).await;
    assert_eq!(told, Ok(ASKED.to_string()));
    assert_eq!(world.notices.sent().len(), 1);
}
