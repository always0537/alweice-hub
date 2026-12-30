use axum::extract::{Extension, Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::json;

use crate::SessionsState;
use hub_base::auth::Auth;
use hub_base::error::ApiError;

pub const QUOTAS_PATH: &str = "/api/quotas";
pub const ALLOW_EXTRA_PATH: &str = "/api/quotas/{agent}/allow-extra";

pub(crate) fn routes() -> Router<SessionsState> {
    Router::new()
        .route(QUOTAS_PATH, get(list))
        .route(ALLOW_EXTRA_PATH, post(allow_extra))
}

async fn list(State(state): State<SessionsState>) -> Response {
    let sessions = &state.sessions;
    let (seq, quotas) = sessions.quotas().snapshot(|| sessions.seq());
    Json(json!({ "seq": seq, "quotas": quotas })).into_response()
}

async fn allow_extra(
    State(state): State<SessionsState>,
    auth: Option<Extension<Auth>>,
    Path(agent): Path<String>,
    headers: HeaderMap,
) -> Response {
    if let Err(e) = hub_base::auth::allow_browser(auth.as_deref(), &headers) {
        return ApiError::into_response(e);
    }
    state.sessions.quotas().allow_extra(&state.sessions, &agent);
    StatusCode::NO_CONTENT.into_response()
}
