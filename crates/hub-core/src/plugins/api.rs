//! `/api/plugins*` (PRD-53): thin HTTP wrappers for a browser only ([`allow_browser`]). What is
//! installed runs in the user's agents, so this Hub's token alone neither changes nor reads it.

use std::sync::Arc;

use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Extension, Json, Router};
use serde_json::json;

use crate::auth::{Auth, allow_browser};
use crate::server::AppState;

pub(crate) const JOBS_PATH: &str = "/api/plugins/jobs";

pub(crate) fn routes() -> Router<Arc<AppState>> {
    Router::new().route(JOBS_PATH, get(jobs))
}

/// `GET /api/plugins/jobs`: `{"jobs":[…]}`. Asks no agent and reads no marketplace, so the web
/// app can call it as often as it hears of a change.
async fn jobs(
    State(_state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
) -> Response {
    if let Err(e) = allow_browser(auth.as_deref(), &headers) {
        return e.into_response();
    }
    Json(json!({ "jobs": [] })).into_response()
}
