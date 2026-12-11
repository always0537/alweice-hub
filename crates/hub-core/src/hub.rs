//! `GET /api/hub` and `POST /api/hub/stop`: what a CLI of any version needs to see and stop the
//! running core. Like `GET /api/auth/state`, their paths and fields never change and they do
//! not depend on the API version, so a newer CLI can always stop an older core.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::json;

use crate::API_VERSION;
use crate::auth::Auth;
use crate::error::ApiError;
use crate::server::AppState;

pub const HUB_PATH: &str = "/api/hub";
pub const STOP_PATH: &str = "/api/hub/stop";

/// `{"api":1,"version":"0.3.0","pid":1234}`, with a sign-in cookie or the token.
pub(crate) async fn info(State(state): State<Arc<AppState>>) -> Json<serde_json::Value> {
    Json(json!({
        "api": API_VERSION,
        "version": state.config.hooks.version(),
        "pid": std::process::id(),
    }))
}

/// Only with the CLI token: a browser page must not be able to stop the core, even one the
/// user is signed in to. Answers 202 and then stops as on Ctrl+C; again while stopping, 202
/// again.
pub(crate) async fn stop(State(state): State<Arc<AppState>>, req: Request) -> Response {
    if !matches!(req.extensions().get::<Auth>(), Some(Auth::Bearer)) {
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
