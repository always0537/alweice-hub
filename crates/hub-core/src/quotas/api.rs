//! `GET /api/quotas`: the quota service's entries, behind the sign-in gate (DESIGN-17 I3).

use std::sync::Arc;

use axum::extract::State;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::json;

use crate::server::AppState;

pub const QUOTAS_PATH: &str = "/api/quotas";

pub(crate) fn routes() -> Router<Arc<AppState>> {
    Router::new().route(QUOTAS_PATH, get(list))
}

/// `GET /api/quotas`: `{"seq":…,"quotas":[…]}`, the agents in id order; every `agent.quota`
/// with a larger `seq` is newer than the list.
async fn list(State(state): State<Arc<AppState>>) -> Response {
    let sessions = &state.sessions;
    let (seq, quotas) = sessions.quotas().snapshot(|| sessions.seq());
    Json(json!({ "seq": seq, "quotas": quotas })).into_response()
}
