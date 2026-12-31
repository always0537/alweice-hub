use axum::body::Bytes;
use axum::extract::State;
use axum::extract::rejection::BytesRejection;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use hub_base::auth::Auth;
use hub_base::body::object;
use hub_base::error::ApiError;
use hub_base::lock::browser_sign_in;
use serde_json::{Value, json};

use crate::PullsState;

pub(crate) fn routes() -> Router<PullsState> {
    Router::new()
        .route("/api/pulls", get(list))
        .route("/api/pulls/refresh", post(refresh))
}

async fn list(State(state): State<PullsState>, auth: Option<Extension<Auth>>) -> Response {
    match browser_sign_in(auth) {
        Ok(_) => Json(state.pulls.view()).into_response(),
        Err(refused) => refused,
    }
}

async fn refresh(
    State(state): State<PullsState>,
    auth: Option<Extension<Auth>>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if let Err(refused) = browser_sign_in(auth) {
        return refused;
    }
    match read_max_age(body) {
        Ok(max_age) => state.pulls.refresh(max_age),
        Err(e) => return e.into_response(),
    }
    (StatusCode::ACCEPTED, Json(json!({}))).into_response()
}

fn read_max_age(body: Result<Bytes, BytesRejection>) -> Result<i64, ApiError> {
    let body = object(body)?;
    let max_age = body.get("maxAge").and_then(Value::as_u64);
    let max_age =
        max_age.ok_or_else(|| ApiError::bad_request("\"maxAge\" must be a number of seconds."))?;
    Ok(i64::try_from(max_age).unwrap_or(i64::MAX))
}

#[cfg(test)]
mod tests;
