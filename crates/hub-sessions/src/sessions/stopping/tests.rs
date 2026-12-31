use std::time::Duration;

use hub_live::still_working::StillWorking;
use serde_json::{Value, json};
use tokio::sync::watch;
use tokio::time::Instant;

use super::STOPPED_AFTER;
use crate::sessions::live::tests::{
    background, bg_item, delay, ev, live, on_prompt, request, subscribe, sync, turn_done,
    until_kind,
};
use crate::sessions::tests::team::{Rig, new_script};
use crate::sessions::tests::{Fixture, lead_of};
use crate::sessions::{HandedBy, SessionState};

const LONG: Duration = Duration::from_secs(60);
const PAUSE: Duration = Duration::from_secs(4);

fn wait(time: Duration) -> Value {
    delay(u64::try_from(time.as_millis()).unwrap())
}

async fn next_change(waiting: &mut watch::Receiver<Vec<StillWorking>>) -> Vec<(bool, usize)> {
    let limit = Duration::from_secs(600);
    let changed = tokio::time::timeout(limit, waiting.changed()).await;
    changed.expect("no change came").unwrap();
    let now = waiting.borrow_and_update();
    now.iter().map(|one| (one.turn, one.background)).collect()
}

#[tokio::test(start_paused = true)]
async fn a_short_pause_is_no_stop() {
    let fx = Fixture::new();
    let steps = json!([
        background(json!([bg_item("b0", 1)])),
        wait(LONG),
        turn_done(),
        wait(LONG),
        background(json!([])),
        wait(PAUSE),
        ev("turn_started", json!({})),
        wait(LONG),
        turn_done(),
        wait(PAUSE),
        ev("reply_arrived", json!({})),
    ]);
    fx.write_script(live(json!({}), on_prompt(steps)));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    fx.create(&sessions, "go").await;
    until_kind(&mut sub, "session.turn_started").await;
    let mut waiting = sessions.waiting();
    sessions.ask_to_stop().await;

    assert_eq!(next_change(&mut waiting).await, [(true, 1)]);
    assert_eq!(next_change(&mut waiting).await, [(false, 1)]);
    let only_the_shell = Instant::now();
    assert_eq!(next_change(&mut waiting).await, [(true, 0)]);
    let again = Instant::now();
    assert!(again - only_the_shell >= LONG + PAUSE);
    assert_eq!(next_change(&mut waiting).await, []);
    assert!(again.elapsed() >= LONG + PAUSE + STOPPED_AFTER);
}

#[tokio::test]
async fn a_worker_that_waits_for_its_lead() {
    let fx = Fixture::new();
    let asks = on_prompt(json!([request("q1")]));
    fx.write_script(live(json!({"agentSessionId": null}), asks));
    let sessions = fx.open();
    let lead = fx.create(&sessions, "ask").await;
    let worker = fx.create(&sessions, "ask").await;
    sessions
        .set_lead(&worker, Some(lead_of(&lead)))
        .await
        .unwrap();
    for id in [&lead, &worker] {
        while sessions.state_of(id).state != SessionState::Waiting {
            tokio::task::yield_now().await;
        }
    }
    sessions.ask_to_stop().await;
    let waiting = sessions.waiting();
    let of = |id: &str| {
        let waiting = waiting.borrow();
        let one = waiting.iter().find(|one| one.id == id).unwrap();
        (one.needs_you, one.turn)
    };
    assert_eq!(of(&worker), (false, true));
    assert!(of(&lead).0);

    let request_id = sessions.asks_of(&worker)[0].request_id.clone();
    let to_user = sessions.hand_to_user(&worker, &request_id, HandedBy::Lead, None);
    to_user.await.unwrap();
    sync(&sessions, &worker).await;
    assert!(of(&worker).0);
    assert_eq!(waiting.borrow().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn one_the_lead_ends_is_not_waited_for() {
    let rig = Rig::new();
    rig.write_script(new_script(json!({
        "prompts": [{"steps": [request("q1")]}],
        "close": {"exit": false},
        "addPrompts": [{"read": "never"}],
    })));
    let id = rig.create("ask").await;
    rig.wait_request(&id).await;
    rig.sessions.ask_to_stop().await;
    let waiting = rig.sessions.waiting();
    assert_eq!(waiting.borrow().len(), 1);
    rig.sessions.end_for_lead(&id).await.unwrap();
    assert!(waiting.borrow().is_empty());
}
