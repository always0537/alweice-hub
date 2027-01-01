use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Extension, Json, Router};
use hub_base::auth::Auth;
use hub_base::error::ApiError;
use hub_base::lock::browser_sign_in;
use serde_json::json;

use crate::SchedulesState;
use crate::schedule::Button;

#[cfg(test)]
mod tests;

pub(crate) fn routes() -> Router<SchedulesState> {
    Router::new()
        .route("/api/schedules", get(list))
        .route("/api/schedules/{id}", delete(remove))
        .route("/api/schedules/{id}/run", post(run))
        .route("/api/schedules/{id}/pause", post(pause))
        .route("/api/schedules/{id}/resume", post(resume))
}

fn not_found() -> Response {
    let message = "Schedule not found.";
    ApiError::new(StatusCode::NOT_FOUND, "SCHEDULE_NOT_FOUND", message).into_response()
}

async fn list(State(state): State<SchedulesState>, auth: Option<Extension<Auth>>) -> Response {
    if let Err(refused) = browser_sign_in(auth) {
        return refused;
    }
    match state.list().await {
        Ok((schedules, seq)) => Json(json!({ "schedules": schedules, "seq": seq })).into_response(),
        Err(e) => state.internal("list schedules", e).into_response(),
    }
}

async fn remove(
    State(state): State<SchedulesState>,
    auth: Option<Extension<Auth>>,
    Path(id): Path<String>,
) -> Response {
    if let Err(refused) = browser_sign_in(auth) {
        return refused;
    }
    match state.delete(&id).await {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => not_found(),
        Err(e) => state.internal("delete a schedule", e).into_response(),
    }
}

async fn press(
    state: SchedulesState,
    auth: Option<Extension<Auth>>,
    id: &str,
    button: Button,
) -> Response {
    if let Err(refused) = browser_sign_in(auth) {
        return refused;
    }
    match state.press(id, button).await {
        Ok(Some(schedule)) => Json(schedule).into_response(),
        Ok(None) => not_found(),
        Err(e) => state.internal("change a schedule", e).into_response(),
    }
}

async fn run(
    State(state): State<SchedulesState>,
    auth: Option<Extension<Auth>>,
    Path(id): Path<String>,
) -> Response {
    press(state, auth, &id, Button::Run).await
}

async fn pause(
    State(state): State<SchedulesState>,
    auth: Option<Extension<Auth>>,
    Path(id): Path<String>,
) -> Response {
    press(state, auth, &id, Button::Pause).await
}

async fn resume(
    State(state): State<SchedulesState>,
    auth: Option<Extension<Auth>>,
    Path(id): Path<String>,
) -> Response {
    press(state, auth, &id, Button::Resume).await
}
