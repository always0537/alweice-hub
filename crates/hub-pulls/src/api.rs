use axum::body::Bytes;
use axum::extract::rejection::{BytesRejection, QueryRejection};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use hub_base::auth::Auth;
use hub_base::body::object;
use hub_base::error::ApiError;
use hub_base::lock::browser_sign_in;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::PullsState;

pub(crate) fn routes() -> Router<PullsState> {
    Router::new()
        .route("/api/pulls", get(list))
        .route("/api/pulls/refresh", post(refresh))
        .route("/api/pulls/details", get(details))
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

#[derive(Deserialize)]
struct Which {
    key: String,
}

fn gone() -> ApiError {
    let message = "This PR is no longer open.";
    ApiError::new(StatusCode::NOT_FOUND, "PULL_GONE", message)
}

async fn details(
    State(state): State<PullsState>,
    auth: Option<Extension<Auth>>,
    which: Result<Query<Which>, QueryRejection>,
) -> Response {
    if let Err(refused) = browser_sign_in(auth) {
        return refused;
    }
    let Ok(Query(which)) = which else {
        return ApiError::bad_request("\"key\" is missing.").into_response();
    };
    match state.pulls.details(&which.key).await {
        Some(details) => Json(details).into_response(),
        None => gone().into_response(),
    }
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
