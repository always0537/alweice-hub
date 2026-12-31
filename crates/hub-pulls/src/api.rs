use axum::body::Bytes;
use axum::extract::rejection::{BytesRejection, QueryRejection};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use hub_base::auth::Auth;
use hub_base::body::{object, string_field};
use hub_base::error::ApiError;
use hub_base::lock::browser_sign_in;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::PullsState;
use crate::act::{Action, Outcome, Seen};
use crate::hosts::MergeHow;
use crate::pull::Method;

pub(crate) fn routes() -> Router<PullsState> {
    Router::new()
        .route("/api/pulls", get(list))
        .route("/api/pulls/refresh", post(refresh))
        .route("/api/pulls/details", get(details))
        .route("/api/pulls/merge", post(merge))
        .route("/api/pulls/approve", post(approve))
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
        None => Outcome::Gone.answer().map(Json).into_response(),
    }
}

async fn merge(
    State(state): State<PullsState>,
    auth: Option<Extension<Auth>>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if let Err(refused) = browser_sign_in(auth) {
        return refused;
    }
    let (key, seen, how) = match read_merge(body) {
        Ok(read) => read,
        Err(e) => return e.into_response(),
    };
    let outcome = state.pulls.act(&key, seen, Action::Merge(how)).await;
    outcome.answer().map(Json).into_response()
}

async fn approve(
    State(state): State<PullsState>,
    auth: Option<Extension<Auth>>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if let Err(refused) = browser_sign_in(auth) {
        return refused;
    }
    let read = object(body).and_then(|body| read_seen(&body));
    let (key, seen) = match read {
        Ok(read) => read,
        Err(e) => return e.into_response(),
    };
    let outcome = state.pulls.act(&key, seen, Action::Approve).await;
    let done = outcome.answer().map(|_| Json(json!({})));
    done.into_response()
}

fn read_seen(body: &Map<String, Value>) -> Result<(String, Seen), ApiError> {
    let key = string_field(body, "key")?.to_string();
    let head = match body.get("head") {
        Some(Value::Null) => None,
        Some(Value::String(head)) => Some(head.clone()),
        _ => return Err(ApiError::bad_request("\"head\" must be a string or null.")),
    };
    let updated_at = body.get("updatedAt").and_then(Value::as_i64);
    let updated_at =
        updated_at.ok_or_else(|| ApiError::bad_request("\"updatedAt\" must be a number."))?;
    Ok((key, Seen { head, updated_at }))
}

fn read_merge(body: Result<Bytes, BytesRejection>) -> Result<(String, Seen, MergeHow), ApiError> {
    let body = object(body)?;
    let (key, seen) = read_seen(&body)?;
    let method = body.get("method").and_then(|m| Method::deserialize(m).ok());
    let method = method.ok_or_else(|| {
        ApiError::bad_request("\"method\" must be \"squash\", \"merge\" or \"rebase\".")
    })?;
    let delete_branch = body.get("deleteBranch").and_then(Value::as_bool);
    let delete_branch = delete_branch
        .ok_or_else(|| ApiError::bad_request("\"deleteBranch\" must be true or false."))?;
    let how = MergeHow {
        method,
        delete_branch,
    };
    Ok((key, seen, how))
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
