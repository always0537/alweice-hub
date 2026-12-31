use std::sync::Arc;

use super::*;
use crate::machines::tests::harness;
use crate::push::testing::TestBrowser;
use crate::state::tests::{answer_of, browser, refused, state_with};
use crate::testing::push::sub_body;

#[tokio::test]
async fn refuses_what_is_not_a_subscription() {
    let h = harness(Vec::new());
    let state = state_with(&h, Arc::default()).await;
    let phone = TestBrowser::new();
    let good = sub_body("https://fcm.googleapis.com/push/a", &phone, None);
    let with = |key: &str, value: Value| {
        let mut body = good.clone();
        body[key] = value;
        body.to_string()
    };
    let with_key = |key: &str, value: Value| {
        let mut body = good.clone();
        body["keys"][key] = value;
        body.to_string()
    };
    let without = |key: &str| {
        let mut body = good.clone();
        body.as_object_mut().unwrap().remove(key);
        body.to_string()
    };
    let without_key = |key: &str| {
        let mut body = good.clone();
        body["keys"].as_object_mut().unwrap().remove(key);
        body.to_string()
    };
    let bodies = [
        "not json".to_string(),
        "[]".to_string(),
        "\"a string\"".to_string(),
        without("endpoint"),
        without("keys"),
        without_key("p256dh"),
        without_key("auth"),
        with("endpoint", json!(42)),
        with("keys", json!("keys")),
        with_key("p256dh", json!(42)),
        with_key("p256dh", json!(URL_SAFE_NO_PAD.encode([4u8; 64]))),
        with_key("auth", json!("not base64url!")),
        with_key("auth", json!(URL_SAFE_NO_PAD.encode([1u8; 15]))),
        with("endpoint", json!("ftp://127.0.0.1/push/a")),
        with("endpoint", json!("not a url")),
        with("test", json!("yes")),
        with("test", json!(1)),
    ];
    let put = |body: String| subscribe(State(state.clone()), browser(), Ok(Bytes::from(body)));
    let refusal = refused(400, "BAD_REQUEST", "That isn't a push subscription.");
    for body in bodies {
        let answer = put(body.clone()).await;
        assert_eq!(answer_of(answer).await, refusal, "{body}");
    }
    assert_eq!(state.push.for_sign_in("a").await, Ok(None));

    let padded = with_key("auth", json!(format!("{}==", phone.auth_b64())));
    assert_eq!(put(padded).await.status(), StatusCode::NO_CONTENT);
    let saved = state.push.for_sign_in("a").await.unwrap().unwrap();
    assert_eq!(saved.auth, phone.auth());
}
