use std::sync::Arc;

use hub_machines::messages::Sight;
use serde_json::json;

use super::*;
use crate::decisions::tests::ask;
use crate::fake::{THERE, World};
use crate::reports::tests::{lead, until, worker};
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
        for_worker: true,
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
        ("L", long, ActError::Unknown, too_long),
        ("W", Value::Null, ActError::Unknown, not_yours),
    ] {
        let world = world(waiting()).await;
        world.here.fail(move |_| Some(error.clone()));
        assert_eq!(pass_on(&world, by, note).await, Err(why.to_string()));
        assert_eq!(world.notices.sent(), []);
    }
}

async fn call(teams: &Arc<Inner>) -> Result<String, String> {
    let args = json!({"worker": "W", "request": "g1-q1", "note": "Is that OK?"});
    match teams.clone().ask_user("L", &args).await {
        ToolOutcome::Ok(text) => Ok(text),
        ToolOutcome::Err(text) => Err(text),
        other => panic!("{other:?}"),
    }
}

async fn away(is_cut_off_first: bool) -> (World, Arc<Inner>) {
    let there = [lead(json!({"title": "Ship"})), asking(waiting())];
    let world = World::known(&[], &there).await;
    let mut cut_off = is_cut_off_first;
    world.there.fail(move |_| {
        let offline = ActError::Offline {
            machine: "dev-box".to_string(),
        };
        Some(if std::mem::take(&mut cut_off) {
            ActError::Unknown
        } else {
            offline
        })
    });
    let teams = world.teams(true);
    (world, teams)
}

#[tokio::test(start_paused = true)]
async fn the_user_is_notified_once_however_often_the_answer_is_lost() {
    let (world, teams) = away(true).await;
    assert_eq!(call(&teams).await, Err(KEEPS_TRYING.to_string()));
    let passed = json!({"asks": [ask("g1-q1", "user", Some("lead"))]});
    assert_eq!(call(&teams).await, Err(KEEPS_TRYING.to_string()));
    assert_eq!(world.notices.sent(), []);
    world.there.fail(|_| None);
    world.change_there("W", passed);
    until("the notice", || !world.notices.sent().is_empty()).await;
    assert_eq!(call(&teams).await, Ok(ALREADY_ASKED.to_string()));
    assert_eq!(world.notices.sent(), [notice(Some(THERE))]);
}

#[tokio::test(start_paused = true)]
async fn a_request_never_sent_is_not_tried_again() {
    let (world, teams) = away(false).await;
    let offline = "dev-box is offline.";
    assert_eq!(call(&teams).await, Err(offline.to_string()));
    assert_eq!(world.there.calls().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_request_of_another_run_is_not_passed_on() {
    let (world, teams) = away(true).await;
    assert_eq!(call(&teams).await, Err(KEEPS_TRYING.to_string()));
    world.disconnect();
    world
        .wait("the machine to go", |live| !live.is_online(THERE))
        .await;
    world.there.runs_as("r2");
    world.there.fail(|_| None);
    let before = world.there.calls().len();
    world.connect();
    until("the end", || teams.passing().is_empty()).await;
    assert_eq!(world.there.calls()[before..], Vec::<String>::new());
    assert_eq!(world.notices.sent(), []);
}

#[tokio::test(start_paused = true)]
async fn what_the_hub_asked_meanwhile_gets_no_second_notice() {
    let (world, teams) = away(true).await;
    assert_eq!(call(&teams).await, Err(KEEPS_TRYING.to_string()));
    let hubs = json!({"asks": [ask("g1-q1", "user", Some("hub"))]});
    world.change_there("W", hubs);
    let is_with_the_user = |seen: &Seen| seen.session.asks[0].to == WaitsFor::User;
    world.wait_for(THERE, "W", is_with_the_user).await;
    world.there.fail(|_| None);
    until("the end", || teams.passing().is_empty()).await;
    assert_eq!(world.notices.sent(), []);
}

fn run_by(hub: &str) -> Value {
    json!({"team": {"hub": hub, "held": false, "elsewhere": []}})
}

#[tokio::test(start_paused = true)]
async fn a_request_of_a_team_another_hub_took_is_not_passed_on() {
    let passed_on = ask("g1-q1", "user", Some("lead"));
    let mut answered = passed_on.clone();
    answered["outcome"] = json!({"label": "Allow", "by": "user"});
    for (meanwhile, notices) in [(waiting(), 0), (passed_on, 1), (answered, 0)] {
        let (world, teams) = away(true).await;
        assert_eq!(call(&teams).await, Err(KEEPS_TRYING.to_string()));
        world.there.change("W", &json!({ "asks": [meanwhile] }));
        world.disconnect();
        let is_away = |live: &LiveSessions| !live.is_online(THERE);
        world.wait("the machine to go", is_away).await;
        world.there.change("L", &run_by("01HUX"));
        world.there.fail(|_| None);
        let before = world.there.calls().len();
        world.connect();
        until("the end", || teams.passing().is_empty()).await;
        assert_eq!(world.there.calls()[before..], Vec::<String>::new());
        assert_eq!(world.notices.sent().len(), notices);
    }
}

#[tokio::test(start_paused = true)]
async fn the_lead_of_a_team_another_hub_runs_decides_nothing() {
    let mut taken = lead(json!({}));
    taken["team"] = run_by("01HUX")["team"].clone();
    let world = World::known(&[taken, asking(waiting())], &[]).await;
    let teams = world.teams(true);
    let sight = TeamSight(Arc::downgrade(&teams));
    let args = json!({"worker": "W", "request": "g1-q1", "decision": "allow"});
    for tool in ["answer_worker", "ask_user"] {
        let told = sight.call("L", tool, &args).await;
        let Some(ToolOutcome::Err(why)) = told else {
            panic!("{told:?}");
        };
        assert_eq!(why, crate::open::TAKEN);
    }
    assert_eq!(world.here.calls(), Vec::<String>::new());
}

fn done(again: bool) -> SessionNotice {
    SessionNotice {
        kind: NoticeKind::Done,
        again,
        for_worker: false,
        ..notice(None)
    }
}

#[tokio::test(start_paused = true)]
async fn the_notice_of_a_request_goes_out_and_leaves_a_held_done_held() {
    let world = world(waiting()).await;
    let teams = world.teams(true);
    let gate = &teams.notices;
    assert_eq!(gate.decide(done(false)).await, None);
    assert_eq!(call(&teams).await, Ok(ASKED.to_string()));
    let sent = world.notices.sent().remove(0);
    assert_eq!(gate.decide(sent.clone()).await, Some(sent));
    world.change_here("W", json!({"asks": []}));
    assert_eq!(gate.decide(done(true)).await, Some(done(true)));
}
