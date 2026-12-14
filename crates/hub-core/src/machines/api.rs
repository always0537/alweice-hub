//! `/api/machines*` (PRD-33 C5): the machine list, and managing the machines on it.

use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use serde_json::json;

use crate::server::AppState;

pub const MACHINES_PATH: &str = "/api/machines";

pub(crate) fn routes() -> Router<Arc<AppState>> {
    Router::new().route(MACHINES_PATH, get(list))
}

/// `GET /api/machines`: `{"machines": [...], "configHosts": [...]}`, the machines oldest first
/// and the `Host` names of the user's ssh config (for adding one). This machine is not on it.
async fn list(State(state): State<Arc<AppState>>) -> Response {
    let machines = state.machines.list();
    let ssh = state.machines.ssh().clone();
    let config_hosts = match tokio::task::spawn_blocking(move || ssh.config_hosts()).await {
        Ok(hosts) => hosts,
        Err(e) => return state.internal("read the ssh config", e).into_response(),
    };
    Json(json!({ "machines": machines, "configHosts": config_hosts })).into_response()
}
