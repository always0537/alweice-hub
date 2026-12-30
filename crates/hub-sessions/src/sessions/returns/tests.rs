use std::time::Duration;

use hub_base::stop::StopReason;
use serde_json::{Value, json};
use tokio::sync::mpsc::unbounded_channel;
use tokio::time::Instant;

use crate::sessions::live::tests::{live, on_prompt, subscribe, turn_done, until};
use crate::sessions::tests::Fixture;

fn ended(event: &Value) -> bool {
    event["data"]["state"] == "ended"
}

#[tokio::test(start_paused = true)]
async fn one_that_hangs_is_given_up() {
    let fx = Fixture::new();
    fx.write_script(live(
        json!({"agentSessionId": null}),
        on_prompt(json!([turn_done()])),
    ));
    let before = fx.open();
    let hanging = before.create(&fx.ok.id, &fx.work_str(), "").await.unwrap();
    let fine = before.create(&fx.ok.id, &fx.work_str(), "").await.unwrap();
    before.shutdown(Some(StopReason::Update)).await;

    fx.write_script(json!({"history": {
        &hanging.agent_session_id: {"hang": true},
        &fine.agent_session_id: {"items": []},
    }}));
    let (notices, mut given) = unbounded_channel();
    let after = fx.open().with_notices(notices);
    after.expect_returns(&fx.data).await;
    let mut sub = subscribe(&after).await;
    let began = Instant::now();
    after.bring_back();
    until(&mut sub, "session.updated", |event| {
        event["session"] == fine.id && event["data"]["returning"] == false
    })
    .await;
    assert!(began.elapsed() < Duration::from_secs(30));
    let seen = until(&mut sub, "session.updated", ended).await;
    assert!(began.elapsed() >= Duration::from_secs(30));

    let last = seen.last().unwrap();
    assert_eq!(last["session"], hanging.id);
    assert_eq!(last["data"]["exitReason"], "No reply within 30 seconds.");
    assert_eq!(last["data"]["returning"], false);
    assert_eq!(last["data"]["attention"], Value::Null);
    assert!(given.try_recv().is_err());
}
