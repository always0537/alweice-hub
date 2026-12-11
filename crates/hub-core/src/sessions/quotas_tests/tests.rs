//! The quota service with real sessions (DESIGN-17 I5): what the actors and the session list
//! tell it. Nothing here reads a real quota.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use crate::quotas::QuotaSettings;
use crate::sessions::Sessions;
use crate::sessions::live::tests::{
    delay, exited, live, subscribe, turn_done, until, until_ended, until_kind,
};
use crate::sessions::tests::{Fixture, S2, S3};

/// The service's settings in these tests.
fn settings(fx: &Fixture) -> QuotaSettings {
    QuotaSettings {
        probe_dir: fx.data.join("quota-probe"),
    }
}

/// `Sessions` on the fixture with the quota service started.
fn open(fx: &Fixture) -> Arc<Sessions> {
    let sessions = Arc::new(fx.open());
    sessions.start_quotas(settings(fx));
    sessions
}

/// Waits (real time, up to 20 seconds) until `check` holds.
async fn eventually(what: &str, check: impl Fn() -> bool) {
    for _ in 0..2000 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("timed out waiting for {what}");
}

/// Waits until the service took every message sent before this call: it takes them in order,
/// so once a marker sent now is seen, the ones before it were taken.
async fn settle(sessions: &Sessions, marker: &str) {
    sessions.quotas().turn_ended(marker);
    eventually(marker, || {
        sessions.quotas().turn_ends().last().map(String::as_str) == Some(marker)
    })
    .await;
}

#[tokio::test]
async fn turn_ends_reach_the_service() {
    let fx = Fixture::new();
    fx.write_script(live(
        json!({}),
        json!({"prompts": [
            {"match": "one", "steps": [turn_done()]},
            {"match": "cut", "steps": [delay(200), exited(json!("exit code 1: boom"))]},
        ]}),
    ));
    let sessions = open(&fx);
    let mut sub = subscribe(&sessions).await;
    let ok = fx.ok.id.clone();

    // A turn ends (the actor tells the service after `session.turn_ended` went out).
    let id = fx.create(&sessions, "one").await;
    until_kind(&mut sub, "session.turn_ended").await;
    eventually("the turn's end", || {
        !sessions.quotas().turn_ends().is_empty()
    })
    .await;
    settle(&sessions, "m1").await;
    assert_eq!(sessions.quotas().turn_ends(), [ok.as_str(), "m1"]);

    // The CLI ends while no turn runs: nothing. The actor would have told the service before
    // the `session.updated` that says the session ended.
    sessions.end(&id).await.unwrap();
    until_ended(&mut sub, &id).await;
    settle(&sessions, "m2").await;
    assert_eq!(sessions.quotas().turn_ends(), [ok.as_str(), "m1", "m2"]);

    // The CLI ends during a turn: that turn ended too (told before `session.updated`).
    fx.write_script(live(
        json!({"agentSessionId": S3}),
        json!({"prompts": [
            {"match": "cut", "steps": [delay(200), exited(json!("exit code 1: boom"))]},
        ]}),
    ));
    let other = fx.create(&sessions, "cut").await;
    until(&mut sub, "session.state", |e| {
        e["data"]["turnRunning"] == true
    })
    .await;
    let events = until_ended(&mut sub, &other).await;
    assert!(
        !events.iter().any(|e| e["type"] == "session.turn_ended"),
        "{events:?}"
    );
    settle(&sessions, "m3").await;
    assert_eq!(
        sessions.quotas().turn_ends(),
        [ok.as_str(), "m1", "m2", ok.as_str(), "m3"]
    );
}

#[tokio::test]
async fn turn_running_is_read_from_live_sessions() {
    let fx = Fixture::new();
    fx.write_script(live(
        json!({"agentSessionId": S2}),
        json!({"prompts": [{"steps": [delay(300), turn_done()]}]}),
    ));
    let sessions = open(&fx);
    let mut sub = subscribe(&sessions).await;
    assert!(!sessions.turn_running(&fx.ok.id));
    fx.create(&sessions, "go").await;
    until(&mut sub, "session.state", |e| {
        e["data"]["turnRunning"] == true
    })
    .await;
    assert!(sessions.turn_running(&fx.ok.id));
    assert!(!sessions.turn_running(&fx.off.id));
    assert!(!sessions.turn_running("no-such-agent"));
    let events: Vec<Value> = until(&mut sub, "session.state", |e| {
        e["data"]["turnRunning"] == false
    })
    .await;
    assert!(events.iter().any(|e| e["type"] == "session.turn_ended"));
    assert!(!sessions.turn_running(&fx.ok.id));
}
