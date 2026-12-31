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

fn body_of(r: Response) -> Value {
    let body = axum::body::to_bytes(r.into_body(), 1024 * 1024);
    let runtime = tokio::runtime::Builder::new_current_thread().build();
    let body = runtime.unwrap().block_on(body);
    serde_json::from_slice(&body.unwrap()).unwrap()
}

fn refused(r: Response) -> (u16, String) {
    let status = r.status().as_u16();
    let message = body_of(r)["error"]["message"].take();
    (status, message.as_str().unwrap().to_string())
}

fn signed_in() -> Option<Extension<Auth>> {
    let id_hash = "browser".to_string();
    Some(Extension(Auth::Cookie { id_hash }))
}

fn sent(body: Value) -> Result<Bytes, BytesRejection> {
    Ok(Bytes::from(body.to_string()))
}

#[test]
fn a_client_id_is_only_for_a_service_that_needs_one() {
    let not_found = (404, "Not found.".to_string());
    let put = |one: &OneService, id: &str| {
        let (state, id) = (State(one.core.state().clone()), Path(id.to_string()));
        let body = sent(json!({ "clientId": "12.34" }));
        one.core.rt.block_on(set_app(state, signed_in(), id, body))
    };
    let one = OneService::with_own_app();
    assert_eq!(refused(put(&one, "nope")), not_found);
    let r = put(&one, "jira");
    assert_eq!(r.status(), StatusCode::OK);
    let shown = body_of(r);
    assert_eq!(shown, serde_json::to_value(one.slot().view()).unwrap());
    assert_eq!(shown["app"]["clientId"], "12.34");

    let one = OneService::jira();
    assert_eq!(refused(put(&one, "jira")), not_found);
    assert_eq!(one.kept_app(), None);

    let r = now_set(&one.services(), &one.slot(), Err(NotSet::Connected));
    assert_eq!(refused(r), (409, "Disconnect Jira first.".to_string()));
}

#[test]
fn a_client_id_is_text() {
    let slot = Slot::new(own_app(jira()), Default::default());
    let message = "\"clientId\" must be a string.".to_string();
    assert_eq!(read(&slot, json!({})), Err(message));
}

#[test]
fn a_callback_brings_a_code_or_an_error() {
    let refused = read_callback(sent(json!({ "state": "s" }))).err().unwrap();
    assert_eq!(refused.status, StatusCode::BAD_REQUEST);
    assert_eq!(refused.message, "\"code\" must be a string.");
    let body = json!({ "state": "s", "error": "x", "errorDescription": "Why." });
    let read = read_callback(sent(body)).ok().unwrap().returned;
    assert!(matches!(
        read,
        Returned::Error { code, description } if code == "x" && description.as_deref() == Some("Why.")
    ));
}
