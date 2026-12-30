use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::json;

use super::{body_of, field, with_token};
use crate::SessionsState;
use crate::sessions::Caller;
use crate::sessions_api::may_talk;

const REPORT_PATH: &str = "/api/sessions/{id}/team/report";
const READ_PATH: &str = "/api/sessions/{id}/team/read";

pub(super) fn routes() -> Router<SessionsState> {
    Router::new()
        .route(REPORT_PATH, get(report))
        .route(READ_PATH, post(read))
}

async fn report(
    State(state): State<SessionsState>,
    caller: Caller,
    Path(id): Path<String>,
) -> Response {
    if let Err(e) = with_token(&caller) {
        return e.into_response();
    }
    if let Err(refused) = may_talk(&state, &id, &caller).await {
        return refused;
    }
    match state.sessions.report(&id).await {
        Ok(report) => Json(report).into_response(),
        Err(e) => state.session_error("report of worker", e),
    }
}

async fn read(
    State(state): State<SessionsState>,
    caller: Caller,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let no: Result<u32, _> =
        body_of(&caller, body).and_then(|body| field(&body, "no", "\"no\" must be a number."));
    let no = match no {
        Ok(no) => no,
        Err(e) => return e.into_response(),
    };
    if let Err(refused) = may_talk(&state, &id, &caller).await {
        return refused;
    }
    match state.sessions.read_report(&id, no.into()).await {
        Ok(()) => Json(json!({})).into_response(),
        Err(e) => state.session_error("read report", e),
    }
}
