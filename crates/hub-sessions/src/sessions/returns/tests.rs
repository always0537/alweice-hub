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

fn unread_in_the_list(fx: &Fixture) -> Vec<Value> {
    let conn = fx.conn();
    let sql = "SELECT unread FROM session_returns";
    let unread: String = conn.query_row(sql, [], |r| r.get(0)).unwrap();
    serde_json::from_str(&unread).unwrap()
}

#[tokio::test]
async fn a_locked_database_holds_up_neither_the_stop_nor_the_sessions() {
    let fx = Fixture::new();
    fx.write_script(live(
        json!({}),
        json!({"prompts": [{"steps": []}], "addPrompts": [{"read": "never"}]}),
    ));
    let sessions = fx.open();
    let work = fx.work_str();
    let id = sessions.create(&fx.ok.id, &work, "work").await.unwrap().id;
    let mut unread = Vec::new();
    for text in ["1", "2", "3", "4"] {
        unread.push(sessions.prompt(&id, text, &[]).await.unwrap());
    }
    let left_after = |millis| Instant::now() + Duration::from_millis(millis);

    sessions.begin_shutdown(Some(StopReason::Update), left_after(10_000));
    sessions.write_returns().await;
    assert_eq!(unread_in_the_list(&fx).len(), 4);

    let locked = fx.conn();
    locked.execute_batch("BEGIN IMMEDIATE").unwrap();
    sessions.leave_out_of_the_list(&id, &unread[0]);
    sessions.leave_out_of_the_list(&id, &unread[1]);
    tokio::task::yield_now().await;
    assert_eq!(sessions.owner_label(&id).as_deref(), Some("self"));
    locked.execute_batch("COMMIT").unwrap();
    sessions.list_is_up_to_date().await;
    let left = [json!({"text": "3"}), json!({"text": "4"})];
    assert_eq!(unread_in_the_list(&fx), left);

    sessions.live().stopped_by = Some(left_after(300));
    locked.execute_batch("BEGIN IMMEDIATE").unwrap();
    sessions.leave_out_of_the_list(&id, &unread[2]);
    let given_up = sessions.list_is_up_to_date();
    let within = Duration::from_secs(4);
    tokio::time::timeout(within, given_up).await.unwrap();
    locked.execute_batch("COMMIT").unwrap();
    assert_eq!(unread_in_the_list(&fx), left);
    let log = fx.log_text();
    assert!(log.contains("may get a message again"), "{log}");
}
