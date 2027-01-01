use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, put};
use axum::{Json, Router};
use hub_base::body::object;
use hub_base::error::ApiError;
use serde_json::{Value, json};

use crate::SessionsState;
use crate::sessions::Caller;
use crate::sessions_api::may_talk;

const DEFAULT_PATH: &str = "/api/auto-compact";
const SESSION_PATH: &str = "/api/sessions/{id}/auto-compact";

const MAX_THRESHOLD: u64 = 99;

pub(crate) fn routes() -> Router<SessionsState> {
    Router::new()
        .route(DEFAULT_PATH, get(default).put(set_default))
        .route(SESSION_PATH, put(set_of_session))
}

fn threshold_of(value: &Value) -> Option<u8> {
    let threshold = value.as_u64().filter(|percent| *percent <= MAX_THRESHOLD)?;
    u8::try_from(threshold).ok()
}

fn default_of(body: Result<Bytes, BytesRejection>) -> Result<u8, ApiError> {
    object(body)?
        .get("threshold")
        .and_then(threshold_of)
        .ok_or_else(|| ApiError::bad_request("\"threshold\" must be a whole number from 0 to 99."))
}

fn of_session(body: Result<Bytes, BytesRejection>) -> Result<Option<u8>, ApiError> {
    match object(body)?.get("threshold") {
        Some(Value::Null) => Some(None),
        Some(value) => threshold_of(value).map(Some),
        None => None,
    }
    .ok_or_else(|| {
        ApiError::bad_request("\"threshold\" must be a whole number from 0 to 99, or null.")
    })
}

async fn default(State(state): State<SessionsState>) -> Response {
    match state.sessions.auto_compact_default().await {
        Ok(threshold) => Json(json!({ "threshold": threshold })).into_response(),
        Err(e) => state.session_error("read auto compact", e),
    }
}

async fn set_default(
    State(state): State<SessionsState>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let threshold = match default_of(body) {
        Ok(threshold) => threshold,
        Err(e) => return e.into_response(),
    };
    match state.sessions.set_auto_compact_default(threshold).await {
        Ok(()) => Json(json!({ "threshold": threshold })).into_response(),
        Err(e) => state.session_error("set auto compact", e),
    }
}

async fn set_of_session(
    State(state): State<SessionsState>,
    caller: Caller,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let threshold = match of_session(body) {
        Ok(threshold) => threshold,
        Err(e) => return e.into_response(),
    };
    if let Err(refused) = may_talk(&state, &id, &caller).await {
        return refused;
    }
    match state.sessions.set_auto_compact(&id, threshold).await {
        Ok(session) => Json(session).into_response(),
        Err(e) => state.session_error("set auto compact of session", e),
    }
}

#[cfg(test)]
mod tests;
