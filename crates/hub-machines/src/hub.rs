//! `GET /api/hub` and `POST /api/hub/stop`: what a CLI of any version needs to see and stop the
//! running core. Like `GET /api/auth/state`, their paths never change, fields are only ever
//! added (none is renamed or removed), and they do not depend on the API version, so a newer CLI
//! can always stop an older core.
//!
//! `POST` and `GET /api/hub/update` (PRD-35): this machine updating its own install. They are
//! not covered by the promise above. Every core has them, and they take only the token: another
//! hub updates this machine through them over its SSH tunnel (with this core's token), and a
//! browser must not be able to start an update with a sign-in cookie.

use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use hub_base::API_VERSION;
use hub_base::auth::Auth;
use hub_base::error::ApiError;
use serde_json::json;

use crate::MachinesState;
use crate::errors;
use crate::self_update::{ALREADY_UPDATING, Begin, UpdateResult};

pub const HUB_PATH: &str = "/api/hub";
pub const STOP_PATH: &str = "/api/hub/stop";
pub const UPDATE_PATH: &str = "/api/hub/update";

/// What this core can do beyond its API version, for a hub that connects to it: a feature
/// added later goes on the end, so an older core is told apart by what it lacks rather than by
/// its version number. `files`: reading files (PRD-37); `files-manage`: changing them (PRD-38);
/// `files-transfer`: the endpoints of a transfer between machines, both ends (PRD-39);
/// `files-edit`: reading a text file to edit it and saving the edits (PRD-40); `send-pictures`:
/// pictures sent with a message to an agent (PRD-51); `plugins`: plugin marketplaces, and
/// installing their plugins in the agents (PRD-53); `project-plugins`: turning installed plugins
/// on and off for one project (PRD-54); `plugin-updates`: updating installed plugins, and moving
/// the ones users installed in the agents themselves to the Hub (PRD-55); `plugin-settings`: keeping
/// which plugins are on in the Hub, and listing them without asking the agents (PRD-64);
/// `plugin-auto-update`: updating them by itself, and turning that off (PRD-67);
/// `request-replies`: answering a request of an agent with a message (PRD-70); `service-tools`:
/// giving a session the tools of the services the Hub that starts it is signed in to (PRD-72);
/// `git-changes`: what git sees changed in the folder of a session.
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
];

pub(crate) fn routes() -> Router<MachinesState> {
    Router::new()
        .route(HUB_PATH, get(info))
        .route(STOP_PATH, post(stop))
        .route(UPDATE_PATH, post(update).get(update_state))
}

/// `{"api":2,"version":"0.3.0","pid":1234,"os":"linux","features":["files"]}`, with a sign-in
/// cookie or the token.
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
    }))
}

fn with_token(req: &Request) -> bool {
    matches!(req.extensions().get::<Auth>(), Some(Auth::Bearer))
}

/// Only with the CLI token: a browser page must not be able to stop the core, even one the
/// user is signed in to. Answers 202 and then stops as on Ctrl+C; again while stopping, 202
/// again.
async fn stop(State(state): State<MachinesState>, req: Request) -> Response {
    if !with_token(&req) {
        return ApiError::token_required().into_response();
    }
    // Read the body (`{}`) before answering. The core closes this connection as it stops, and
    // on Windows closing a socket that still holds unread bytes sends a reset, which can make
    // the client lose the 202 already sent; `stop` would then take the core for stuck and end
    // it before it closed hub.db.
    let _ = axum::body::to_bytes(req.into_body(), 64 * 1024).await;
    state.stop_requested.send_replace(true);
    (StatusCode::ACCEPTED, Json(json!({}))).into_response()
}

/// `POST /api/hub/update`: starts updating this machine. 202 `{"status":"running"}` once the
/// update has said it runs.
async fn update(State(state): State<MachinesState>, req: Request) -> Response {
    if !with_token(&req) {
        return ApiError::token_required().into_response();
    }
    // The update restarts this core: read the body first, for the reason `stop` gives.
    let _ = axum::body::to_bytes(req.into_body(), 64 * 1024).await;
    match state.self_update.begin().await {
        Begin::Started => (StatusCode::ACCEPTED, Json(UpdateResult::Running)).into_response(),
        Begin::Running => errors::update_running(ALREADY_UPDATING).into_response(),
        Begin::Busy(message) => errors::update_running(message).into_response(),
        Begin::Other(message) => errors::update_start_failed(message).into_response(),
    }
}

/// `GET /api/hub/update`: how this machine's last update stands, `null` when this core knows of
/// none. Waits until the result the core before this one left has been read: a hub following
/// an update here takes `null` for an update that vanished, and right after the update restarted
/// this core the result is only in the file.
async fn update_state(State(state): State<MachinesState>, req: Request) -> Response {
    if !with_token(&req) {
        return ApiError::token_required().into_response();
    }
    state.self_update.taken_over().await;
    Json(state.self_update.current()).into_response()
}
