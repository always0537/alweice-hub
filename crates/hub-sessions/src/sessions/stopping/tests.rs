use std::time::Duration;

use hub_live::still_working::StillWorking;
use serde_json::{Value, json};
use tokio::sync::watch;
use tokio::time::Instant;

use super::STOPPED_AFTER;
use crate::sessions::live::tests::{
    background, bg_item, delay, ev, live, on_prompt, subscribe, turn_done, until_kind,
};
use crate::sessions::tests::Fixture;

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
