//! A CLI of any version sees and stops the core through `GET /api/hub` and `POST /api/hub/stop`:
//! their paths never change, and their fields are only added to.

use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use hub_base::API_VERSION;
use hub_base::auth::Auth;
use hub_base::error::ApiError;
use hub_base::stop::{StopReason, StopRequest};
use serde_json::{Value, json};
use tokio::sync::watch;

use crate::MachinesState;
use crate::errors;
use crate::self_update::{ALREADY_UPDATING, AskedBy, Begin, Button, UpdateResult};
use crate::update_api;

pub const HUB_PATH: &str = "/api/hub";
pub const STOP_PATH: &str = "/api/hub/stop";
pub const UPDATE_PATH: &str = "/api/hub/update";
pub const UPDATE_NOW_PATH: &str = "/api/hub/update/now";
pub const UPDATE_CANCEL_PATH: &str = "/api/hub/update/cancel";

pub const GENTLE_UPDATE: &str = "gentle-update";

pub const SESSION_TEAMS: &str = "session-teams";
pub const SCHEDULES: &str = "schedules";
pub(crate) const TERMINALS: &str = "terminals";

pub const FEATURES: &[&str] = &[
    "files",
    "files-manage",
    "files-transfer",
    "files-edit",
    "send-pictures",
    "plugins",
    "project-plugins",
    "plugin-updates",
    "plugin-settings",
    "plugin-auto-update",
    "request-replies",
    crate::service_tools::FEATURE,
    "git-changes",
    SESSION_TEAMS,
    GENTLE_UPDATE,
    SCHEDULES,
    TERMINALS,
];

pub(crate) fn routes() -> Router<MachinesState> {
    Router::new()
        .route(HUB_PATH, get(info))
        .route(STOP_PATH, post(stop))
        .route(UPDATE_PATH, post(update).get(update_state))
        .route(UPDATE_NOW_PATH, post(update_now))
        .route(UPDATE_CANCEL_PATH, post(cancel_update))
}

async fn info(State(state): State<MachinesState>) -> Json<serde_json::Value> {
    let os = match hub_platform::host_os() {
        hub_platform::HostOs::Windows => "windows",
        hub_platform::HostOs::Linux => "linux",
    };
    Json(json!({
        "api": API_VERSION,
        "version": state.base_hooks.version(),
        "pid": std::process::id(),
        "os": os,
        "features": FEATURES,
        "hubId": state.hub_id,
    }))
}

fn with_token(req: &Request) -> bool {
    matches!(req.extensions().get::<Auth>(), Some(Auth::Bearer))
}

pub(crate) async fn stop(State(state): State<MachinesState>, req: Request) -> Response {
    if !with_token(&req) {
        return ApiError::token_required().into_response();
    }
    // Read the body first: on Windows closing a socket that still holds unread bytes sends a
    // reset, which can make the client lose the 202 already sent.
    let body = axum::body::to_bytes(req.into_body(), 64 * 1024).await;
    let reason = reason_of(&body.unwrap_or_default());
    let is_first = state.stop_requested.borrow().is_none();
    if is_first && reason.is_some() {
        state.services.keep_over_the_stop(&state.db).await;
    }
    ask_to_stop(&state.stop_requested, reason);
    (StatusCode::ACCEPTED, Json(json!({}))).into_response()
}

fn ask_to_stop(stop_requested: &watch::Sender<Option<StopRequest>>, reason: Option<StopReason>) {
    stop_requested.send_if_modified(|asked| {
        let first = asked.is_none();
        asked.get_or_insert(StopRequest { reason });
        first
    });
}

fn reason_of(body: &[u8]) -> Option<StopReason> {
    let body: Value = serde_json::from_slice(body).ok()?;
    StopReason::from_word(body.get("reason")?.as_str()?)
}

async fn update(State(state): State<MachinesState>, req: Request) -> Response {
    if !with_token(&req) {
        return ApiError::token_required().into_response();
    }
    // Read the body first, for the reason `stop` gives.
    let _ = axum::body::to_bytes(req.into_body(), 64 * 1024).await;
    match state.self_update.begin(AskedBy::Hub).await {
        Begin::Started => (StatusCode::ACCEPTED, Json(UpdateResult::PREPARING)).into_response(),
        Begin::Running => errors::update_running(ALREADY_UPDATING).into_response(),
        Begin::Busy(message) => errors::update_running(message).into_response(),
        Begin::Other(message) => errors::update_start_failed(message).into_response(),
    }
}

async fn update_now(State(state): State<MachinesState>, req: Request) -> Response {
    press(&state, req, Button::Now).await
}

async fn cancel_update(State(state): State<MachinesState>, req: Request) -> Response {
    press(&state, req, Button::Cancel).await
}

async fn press(state: &MachinesState, req: Request, button: Button) -> Response {
    if !with_token(&req) {
        return ApiError::token_required().into_response();
    }
    // Read the body first, for the reason `stop` gives.
    let _ = axum::body::to_bytes(req.into_body(), 64 * 1024).await;
    update_api::pressed(update_api::press_local(state, button))
}

async fn update_state(State(state): State<MachinesState>, req: Request) -> Response {
    if !with_token(&req) {
        return ApiError::token_required().into_response();
    }
    state.self_update.taken_over().await;
    Json(state.self_update.current()).into_response()
}

#[cfg(test)]
mod tests;
