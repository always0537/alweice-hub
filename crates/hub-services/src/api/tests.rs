use super::*;
use crate::app::EnteredApp;
use crate::service::jira;
use crate::testing::one_service::{OneService, app_with_secret, own_app};

fn read(slot: &Slot, body: Value) -> Result<EnteredApp, String> {
    read_app(Ok(Bytes::from(body.to_string())), slot).map_err(|refused| {
        assert_eq!(refused.status, StatusCode::BAD_REQUEST);
        refused.message
    })
}

#[test]
fn what_is_read_of_an_app() {
    let slot = Slot::new(app_with_secret(jira()), Default::default());
    let app = |client_secret: Option<&str>| {
        Ok(EnteredApp {
            client_id: "12.34".to_string(),
            client_secret: client_secret.map(|secret| Secret(secret.to_string())),
        })
    };
    let refused = |message: &str| Err(message.to_string());
    let both = |secret: Value| json!({ "clientId": " 12.34", "clientSecret": secret });
    assert_eq!(read(&slot, both(json!(" me "))), app(Some("me")));
    assert_eq!(read(&slot, json!({ "clientId": "12.34" })), app(None));
    for secret in [json!(12), Value::Null] {
        let message = "\"clientSecret\" must be a string.";
        assert_eq!(read(&slot, both(secret)), refused(message));
    }
    let message = "The client secret must be 1 to 200 letters, digits or symbols, without spaces.";
    assert_eq!(read(&slot, both(json!(""))), refused(message));

    let slot = Slot::new(own_app(jira()), Default::default());
    let message = "Jira has no client secret here.";
    assert_eq!(read(&slot, both(json!("me"))), refused(message));
    assert_eq!(read(&slot, json!({ "clientId": "12.34" })), app(None));
}

#[test]
fn a_missing_secret_is_asked_for() {
    let one = OneService::with_app_secret();
    let r = now_set(&one.services(), &one.slot(), Err(NotSet::NoClientSecret));
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);
    let body = one
        .core
        .rt
        .block_on(axum::body::to_bytes(r.into_body(), 1024));
    let body = String::from_utf8(body.unwrap().to_vec()).unwrap();
    assert!(body.contains("\"Enter the client secret too.\""), "{body}");
}

#[test]
fn the_issuer_is_read_as_it_came() {
    let read = |body: Value| {
        let read = read_callback(Ok(Bytes::from(body.to_string())));
        read.map(|read| read.issuer).map_err(|e| e.message)
    };
    let issuer = "https://a.example/b/";
    let code = json!({ "state": "s", "code": "c", "iss": issuer });
    assert_eq!(read(code), Ok(Some(issuer.to_string())));
    let error = json!({ "state": "s", "error": "access_denied", "iss": issuer });
    assert_eq!(read(error), Ok(Some(issuer.to_string())));
    assert_eq!(read(json!({ "state": "s", "code": "c" })), Ok(None));
    let refused = Err("\"iss\" must be a string.".to_string());
    assert_eq!(
        read(json!({ "state": "s", "code": "c", "iss": 1 })),
        refused
    );
}
