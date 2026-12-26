//! `GET /api/quotas`: the quota service's entries, behind the sign-in gate (DESIGN-17 I3), and
//! letting an agent held back spend extra usage (PRD-58).

use std::sync::Arc;

use axum::extract::{Extension, Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::json;

use crate::auth::Auth;
use crate::error::ApiError;
use crate::server::AppState;

pub const QUOTAS_PATH: &str = "/api/quotas";
pub const ALLOW_EXTRA_PATH: &str = "/api/quotas/{agent}/allow-extra";

pub(crate) fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route(QUOTAS_PATH, get(list))
        .route(ALLOW_EXTRA_PATH, post(allow_extra))
}

/// `GET /api/quotas`: `{"seq":…,"quotas":[…]}`, the agents in id order; every `agent.quota`
/// with a larger `seq` is newer than the list.
async fn list(State(state): State<Arc<AppState>>) -> Response {
    let sessions = &state.sessions;
    let (seq, quotas) = sessions.quotas().snapshot(|| sessions.seq());
    Json(json!({ "seq": seq, "quotas": quotas })).into_response()
}

/// `POST /api/quotas/{agent}/allow-extra`: the agent may spend extra usage until the reset its
/// work is held back for; `204`, also when it is not held back (any more). A browser's only: it
/// spends the user's money, so no agent may ask for it with this core's token.
async fn allow_extra(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    Path(agent): Path<String>,
    headers: HeaderMap,
) -> Response {
    if let Err(e) = crate::auth::allow_browser(auth.as_deref(), &headers) {
        return ApiError::into_response(e);
    }
    state.sessions.quotas().allow_extra(&state.sessions, &agent);
    StatusCode::NO_CONTENT.into_response()
}
