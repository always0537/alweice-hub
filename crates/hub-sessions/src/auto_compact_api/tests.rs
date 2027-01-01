use hub_base::testing::assert_error;
use serde_json::{Value, json};

use super::*;
use crate::sessions::live_tests::{data_of, ready_now, subscribe};
use crate::sessions::tests::app::{By, TOKEN_ALONE};
use crate::sessions::tests::team::Rig;

const DEFAULT_RANGE: &str = "\"threshold\" must be a whole number from 0 to 99.";
const SESSION_RANGE: &str = "\"threshold\" must be a whole number from 0 to 99, or null.";

fn of(id: &str) -> String {
    SESSION_PATH.replace("{id}", id)
}

fn to(threshold: impl Into<Value>) -> Value {
    json!({ "threshold": threshold.into() })
}

fn not_thresholds() -> [Value; 5] {
    [to(100), to(-1), to(1.5), to("80"), json!({})]
}

#[tokio::test]
async fn the_default_is_kept() {
    let rig = Rig::new();
    let app = rig.app().await;
    let read = || app.ask(TOKEN_ALONE, "GET", DEFAULT_PATH, None);
    let r = read().await;
    assert_eq!((r.status, r.json()), (200, to(80)));
    for threshold in [50, 0] {
        let body = to(threshold);
        let r = app.ask(TOKEN_ALONE, "PUT", DEFAULT_PATH, Some(&body)).await;
        assert_eq!((r.status, r.json()), (200, body.clone()));
        assert_eq!(read().await.json(), body);
    }
    for body in not_thresholds().iter().chain([&to(Value::Null)]) {
        let r = app.ask(TOKEN_ALONE, "PUT", DEFAULT_PATH, Some(body)).await;
        assert_error(&r, 400, "BAD_REQUEST", DEFAULT_RANGE);
    }
    assert_eq!(read().await.json(), to(0));
}

#[tokio::test(start_paused = true)]
async fn a_conversation_has_its_own() {
    let rig = Rig::new();
    let app = rig.app().await;
    let cookie = rig.sign_in(&app).await;
    let page = By::Page(&cookie);
    let id = rig.create("go").await;
    rig.wait_idle(&id).await;
    assert_eq!(rig.listed(&id).await["autoCompact"], Value::Null);
    let mut sub = subscribe(&rig.sessions).await;
    for threshold in [json!(70), Value::Null] {
        let body = to(threshold.clone());
        let r = app.ask(page, "PUT", &of(&id), Some(&body)).await;
        assert_eq!((r.status, &r.json()["autoCompact"]), (200, &threshold));
        let events = ready_now(&mut sub).await;
        let patch = json!({ "autoCompact": threshold });
        assert_eq!(data_of(&events, "session.patch").last(), Some(&&patch));
    }
    for body in not_thresholds() {
        let r = app.ask(page, "PUT", &of(&id), Some(&body)).await;
        assert_error(&r, 400, "BAD_REQUEST", SESSION_RANGE);
    }
    let r = app.ask(TOKEN_ALONE, "PUT", &of(&id), Some(&to(70))).await;
    assert_eq!((r.status, r.code().as_str()), (409, "STARTED_ELSEWHERE"));
    let (gone, body) = (of("01GONE"), to(70));
    let r = app.ask(page, "PUT", &gone, Some(&body)).await;
    assert_error(&r, 404, "SESSION_NOT_FOUND", "Session not found.");
}

#[tokio::test(start_paused = true)]
async fn its_own_stays_when_it_ends_and_is_resumed() {
    let rig = Rig::new();
    let id = rig.create("go").await;
    rig.wait_idle(&id).await;
    rig.sessions.set_auto_compact(&id, Some(70)).await.unwrap();
    rig.end(&id).await;
    assert_eq!(rig.listed(&id).await["autoCompact"], 70);
    let script = crate::sessions::tests::team::answers_at_once();
    rig.write_resumable(&id, script).await;
    rig.resume(&id).await;
    assert_eq!(rig.listed(&id).await["autoCompact"], 70);
}
