use hub_base::lock::LOCK_AFTER_SECS;
use hub_base::testing::{JSON, assert_error};
use serde_json::json;

use crate::sessions::tests::app::{By, TOKEN_ALONE, bearer};
use crate::sessions::tests::team::Rig;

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
