use hub_base::lock::LOCK_AFTER_SECS;
use hub_base::testing::{JSON, assert_error};
use serde_json::json;

use super::*;
use crate::sessions::tests::app::{By, TOKEN_ALONE, bearer};
use crate::sessions::tests::team::Rig;
use crate::testing::alone::Alone;

#[tokio::test(start_paused = true)]
async fn rename_needs_sign_in_same_origin_and_unlocked() {
    let rig = Rig::new();
    let app = rig.app().await;
    let cookie = rig.sign_in(&app).await;
    let id = rig.create("Old").await;
    let before = rig.fx.rows();
    let path = format!("/api/sessions/{id}/title");
    let body = json!({"title": "New\tname"});

    let r = app.ask(By::Nobody, "PUT", &path, Some(&body)).await;
    assert_error(&r, 401, "UNAUTHORIZED", "Sign in first.");

    let evil = [JSON, ("Origin", "http://evil.example")];
    let r = app.send("PUT", &path, &evil, Some(&body)).await;
    assert_eq!((r.status, r.code().as_str()), (403, "CROSS_SITE"));

    let without_type = [("Authorization", bearer())];
    let without_type = without_type.each_ref().map(|(k, v)| (*k, v.as_str()));
    let r = app.send("PUT", &path, &without_type, Some(&body)).await;
    assert_eq!(r.status, 415, "{}", r.body);

    rig.fx.clock.advance(LOCK_AFTER_SECS);
    let r = app.ask(By::Page(&cookie), "PUT", &path, Some(&body)).await;
    assert_error(&r, 423, "LOCKED", "The Hub is locked.");

    assert_eq!(rig.fx.rows(), before);
    let r = app.ask(TOKEN_ALONE, "PUT", &path, Some(&body)).await;
    assert_eq!((r.status, &r.json()["title"]), (200, &json!("New name")));
}

#[tokio::test]
async fn the_list_comes_with_its_number_and_run() {
    let alone = Alone::start().await;
    let sessions = &alone.state.sessions;
    sessions.publish("session.x", None, json!({}));
    let answer = alone.ask("GET", SESSIONS_PATH, "").await;
    assert_eq!(answer.status, 200, "{}", answer.body);
    let run = sessions.run();
    let listed = json!({"sessions": [], "seq": 1, "run": run});
    assert_eq!(answer.json(), listed);
}

#[tokio::test]
async fn a_reply_is_text_and_comes_alone() {
    let alone = Alone::start().await;
    let path = "/api/sessions/s1/requests/g1-q1";
    for (body, message) in [
        (json!({"reply": 1}), "\"reply\" must be a string."),
        (
            json!({"reply": "x", "optionId": "allow"}),
            "\"reply\" can't be sent together with an answer.",
        ),
    ] {
        let answer = alone.ask("POST", path, body.to_string()).await;
        assert_eq!(
            (answer.status, answer.code()),
            (400, "BAD_REQUEST".to_string())
        );
        assert_eq!(answer.json()["error"]["message"], message);
    }
}

#[tokio::test]
async fn a_recent_folder_has_its_path_and_number() {
    let alone = Alone::start().await;
    let id = alone.add_agent("claude", None, "work").id;
    let sql = "INSERT INTO recent_folders (agent_id, folder_key, path, used)
               VALUES (?1, 'a', '/a', 1), (?1, 'b', '/b', 3)";
    alone.conn().execute(sql, [&id]).unwrap();
    let path = RECENT_FOLDERS_PATH.replace("{id}", &id);
    let answer = alone.ask("GET", &path, "").await;
    assert_eq!(answer.status, 200, "{}", answer.body);
    let folders = json!([{"path": "/b", "used": 3}, {"path": "/a", "used": 1}]);
    assert_eq!(answer.json(), json!({ "folders": folders }));
}
