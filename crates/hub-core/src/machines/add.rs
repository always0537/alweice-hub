//! Adding a machine (PRD-33 C9).

use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Extension, State};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use hub_ssh::{Resolved, SshError, parse_target};
use serde_json::{Value, json};

use super::probes::Probed;
use crate::auth::Auth;
use crate::body::object;
use crate::error::ApiError;
use crate::lock::browser_sign_in;
use crate::server::AppState;

pub const PROBE_PATH: &str = "/api/machines/probe";

/// The routes besides `POST /api/machines`, which shares its route with the list.
pub(crate) fn routes() -> Router<Arc<AppState>> {
    Router::new().route(PROBE_PATH, post(probe))
}

/// What a probe that could not be made answers.
fn probe_failed(state: &AppState, target: &str, e: SshError) -> ApiError {
    if let SshError::Io(_) = e {
        return state.internal(&format!("probe {target}"), e);
    }
    state.log.info(&format!("Couldn't probe {target}: {e}"));
    match e {
        SshError::Timeout => ApiError::timeout(),
        SshError::SshMissing => ApiError::ssh_missing(),
        SshError::HostKeyUnknown => ApiError::host_key_unknown(),
        _ => ApiError::unreachable(),
    }
}

/// `POST /api/machines/probe` with `{"target": "..."}`: where the user's ssh config sends the
/// target, the host key it shows and whether the hub's keys log in. Nothing is trusted or
/// written; the probe waits 10 minutes for `POST /api/machines`.
async fn probe(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if let Err(resp) = browser_sign_in(auth) {
        return resp;
    }
    let raw = match object(body) {
        Ok(body) => body
            .get("target")
            .and_then(Value::as_str)
            .map(str::to_string),
        Err(e) => return e.into_response(),
    };
    let Some(target) = raw.as_deref().and_then(|raw| parse_target(raw).ok()) else {
        return ApiError::invalid_target().into_response();
    };
    let shown = raw.unwrap_or_default();
    let ssh = state.machines.ssh();
    let resolved = match ssh.resolve(&target).await {
        Ok(resolved) => resolved,
        Err(e) => return probe_failed(&state, &shown, e).into_response(),
    };
    let probe = match ssh.probe(&target).await {
        Ok(probe) => probe,
        Err(e) => return probe_failed(&state, &shown, e).into_response(),
    };
    let mut body = json!({
        "resolved": resolved_json(&resolved),
        "keyType": probe.key_type,
        "fingerprint": probe.fingerprint,
        "keyWorks": probe.key_works,
        // A config `Host` the user picked is the host as typed too.
        "suggestedName": target.host,
    });
    let id = state
        .probes
        .put(Probed::new(probe, target, Some(resolved), None));
    body["probe"] = Value::String(id);
    Json(body).into_response()
}

fn resolved_json(r: &Resolved) -> Value {
    json!({ "host": r.host, "port": r.port, "user": r.user })
}
