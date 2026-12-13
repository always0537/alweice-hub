//! `/api/push/*` (PRD-25 I1–I3): the Hub's VAPID public key, and this browser's push
//! subscription. Only a signed-in browser may use these routes: the CLI's token gets
//! `403 BROWSER_ONLY`, and a locked browser gets the gate's `423` (none of them is allowed
//! while locked). The subscription is bound to the request's sign-in, one per sign-in.

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Extension, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Map, Value, json};

use super::{NewSubscription, SaveError, SendError, payload};
use crate::auth::Auth;
use crate::error::ApiError;
use crate::lock::browser_sign_in;
use crate::server::AppState;

pub const PUSH_KEY_PATH: &str = "/api/push/key";
pub const PUSH_SUBSCRIPTION_PATH: &str = "/api/push/subscription";

pub(crate) fn routes() -> Router<Arc<AppState>> {
    Router::new().route(PUSH_KEY_PATH, get(key)).route(
        PUSH_SUBSCRIPTION_PATH,
        axum::routing::put(subscribe).delete(unsubscribe),
    )
}

/// `GET /api/push/key`: `{"publicKey": "…"}`, the VAPID public key as the browser's
/// `applicationServerKey` takes it. Made the first time.
async fn key(State(state): State<Arc<AppState>>, auth: Option<Extension<Auth>>) -> Response {
    if let Err(resp) = browser_sign_in(auth) {
        return resp;
    }
    match state.push.public_key().await {
        Ok(key) => Json(json!({ "publicKey": key })).into_response(),
        Err(e) => state.internal("read the VAPID key", e).into_response(),
    }
}

/// The 400 for a body that is not a push subscription.
fn not_a_subscription() -> ApiError {
    ApiError::bad_request("That isn't a push subscription.")
}

/// A subscription's key: base64url (any `=` at the end left out).
fn key_bytes(keys: &Map<String, Value>, name: &str) -> Result<Vec<u8>, ApiError> {
    let text = keys
        .get(name)
        .and_then(Value::as_str)
        .ok_or_else(not_a_subscription)?;
    URL_SAFE_NO_PAD
        .decode(text.trim_end_matches('='))
        .map_err(|_| not_a_subscription())
}

/// The subscription in a `PUT` body (`PushSubscription.toJSON()` and `test`) and whether to
/// send the test notification. Keys it does not know (`expirationTime`) are left alone. The
/// lengths of the keys and the endpoint are checked by `Push::save`.
fn subscription(body: Result<Bytes, BytesRejection>) -> Result<(NewSubscription, bool), ApiError> {
    let body = body.map_err(|e| {
        if e.status() == StatusCode::PAYLOAD_TOO_LARGE {
            ApiError::payload_too_large()
        } else {
            ApiError::bad_request("Could not read the request body.")
        }
    })?;
    let Ok(Value::Object(body)) = serde_json::from_slice::<Value>(&body) else {
        return Err(not_a_subscription());
    };
    let endpoint = body
        .get("endpoint")
        .and_then(Value::as_str)
        .ok_or_else(not_a_subscription)?;
    let keys = body
        .get("keys")
        .and_then(Value::as_object)
        .ok_or_else(not_a_subscription)?;
    let sub = NewSubscription {
        endpoint: endpoint.to_string(),
        p256dh: key_bytes(keys, "p256dh")?,
        auth: key_bytes(keys, "auth")?,
    };
    let test = match body.get("test") {
        None => false,
        Some(Value::Bool(test)) => *test,
        Some(_) => return Err(not_a_subscription()),
    };
    Ok((sub, test))
}

/// `PUT /api/push/subscription`: binds the subscription to this sign-in (its other one goes);
/// with `"test": true`, then sends it the test notification and answers once that is done.
async fn subscribe(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let id_hash = match browser_sign_in(auth) {
        Ok(id_hash) => id_hash,
        Err(resp) => return resp,
    };
    let (sub, test) = match subscription(body) {
        Ok(found) => found,
        Err(e) => return e.into_response(),
    };
    match state.push.save(&id_hash, sub).await {
        Ok(()) => {}
        Err(SaveError::Invalid) => return not_a_subscription().into_response(),
        Err(SaveError::UnknownService) => return ApiError::push_service_unknown().into_response(),
        Err(SaveError::Gone) => return ApiError::push_subscription_gone().into_response(),
        Err(SaveError::Store(e)) => {
            return state
                .internal("save a push subscription", e)
                .into_response();
        }
    }
    if !test {
        return StatusCode::NO_CONTENT.into_response();
    }
    let sub = match state.push.for_sign_in(&id_hash).await {
        Ok(Some(sub)) => sub,
        Ok(None) => {
            return state
                .internal(
                    "send a test notification",
                    "the subscription just saved is not there",
                )
                .into_response();
        }
        Err(e) => {
            return state
                .internal("send a test notification", e)
                .into_response();
        }
    };
    match state.push.send(&sub, &payload::test(), None).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(SendError::Gone) => ApiError::push_subscription_gone().into_response(),
        Err(SendError::Failed(_)) => ApiError::push_send_failed().into_response(),
    }
}

/// `DELETE /api/push/subscription`: this sign-in's subscription goes; `204` also when it had
/// none.
async fn unsubscribe(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
) -> Response {
    let id_hash = match browser_sign_in(auth) {
        Ok(id_hash) => id_hash,
        Err(resp) => return resp,
    };
    match state.push.remove_for(&id_hash).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => state
            .internal("remove a push subscription", e)
            .into_response(),
    }
}
