use hub_base::testing::assert_error;
use serde_json::{Value, json};

use crate::sessions::tests::app::{TOKEN_ALONE, launch_of};
use crate::sessions::tests::team::{Rig, answers_at_once, plain_mail};

fn team_path(id: &str, what: &str) -> String {
    format!("/api/sessions/{id}/team/{what}")
}

#[tokio::test(start_paused = true)]
async fn a_session_started_for_a_mail_gives_its_launch() {
    let rig = Rig::new();
    let app = rig.app().await;
    let id = rig.quiet().await;
    rig.write_resumable(&id, answers_at_once()).await;
    rig.end(&id).await;
    let mail = plain_mail("01W1", "Wake up");
    let body = json!({"id": "m1", "mail": mail, "wake": true, "start": true});
    let path = team_path(&id, "mail");
    let r = app.ask(TOKEN_ALONE, "POST", &path, Some(&body)).await;
    assert_eq!((r.status, &r.json()["id"]), (200, &json!("m1")));
    let (of, launch) = launch_of(&r).unwrap();
    assert_eq!(of, id);
    assert_ne!(launch, "");
    assert_eq!(rig.listed(&id).await["state"], "running");
}

#[tokio::test(start_paused = true)]
async fn a_report_is_read_by_its_number() {
    let rig = Rig::new();
    let app = rig.app().await;
    let id = rig.worker().await;
    rig.end(&id).await;
    let path = team_path(&id, "read");
    for bad in [json!(-1), json!("2"), Value::Null] {
        let body = json!({ "no": bad });
        let r = app.ask(TOKEN_ALONE, "POST", &path, Some(&body)).await;
        assert_error(&r, 400, "BAD_REQUEST", "\"no\" must be a number.");
    }
    assert_eq!(rig.listed(&id).await["report"]["read"], 0);
    let body = json!({"no": 1});
    let r = app.ask(TOKEN_ALONE, "POST", &path, Some(&body)).await;
    assert_eq!((r.status, r.json()), (200, json!({})));
    assert_eq!(rig.listed(&id).await["report"]["read"], 1);
}
