//! `/api/machines*` (PRD-33 C5): the machine list, and managing the machines on it.
//!
//! Anyone signed in may read the list, the CLI's token too. Changing it (renaming, removing,
//! connecting, host keys) takes a signed-in browser: machines are managed only in the web app,
//! and a program holding this Hub's token must not be able to point it at other machines or
//! trust a host key for it. The token gets `403 BROWSER_ONLY`; a locked browser, the gate's
//! `423`.

use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Extension, Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post};
use hub_ssh::{Secret, SshError, parse_target};
use rusqlite::params;
use serde_json::{Value, json};

use super::probes::Probed;
use super::{MachineId, Reason};
use crate::auth::Auth;
use crate::body::{object, string_field};
use crate::error::ApiError;
use crate::lock::browser_sign_in;
use crate::self_update::ALREADY_UPDATING;
use crate::server::AppState;

#[cfg(test)]
mod tests;

pub const MACHINES_PATH: &str = "/api/machines";
pub const MACHINE_PATH: &str = "/api/machines/{id}";
pub const CONNECT_PATH: &str = "/api/machines/{id}/connect";
pub const HOST_KEY_PROBE_PATH: &str = "/api/machines/{id}/host-key/probe";
pub const HOST_KEY_PATH: &str = "/api/machines/{id}/host-key";
pub const TRUST_BUILD_PATH: &str = "/api/machines/{id}/trust-build";

/// A machine name is 1 to this many characters (Unicode scalar values), without the spaces
/// around it.
const NAME_MAX_CHARS: usize = 40;

pub(crate) fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route(MACHINES_PATH, get(list).post(super::add::add))
        .route(MACHINE_PATH, patch(rename).delete(remove))
        .route(CONNECT_PATH, post(connect))
        .route(HOST_KEY_PROBE_PATH, post(check_host_key))
        .route(HOST_KEY_PATH, post(accept_host_key))
        .route(TRUST_BUILD_PATH, post(trust_build))
        .merge(super::add::routes())
}

/// `409 UPDATE_RUNNING` while the machine's hub updates (PRD-35 decision 20): reconnecting,
/// removing or redeploying it would act on the remote hub in the middle of that. Renaming does
/// not touch the remote and is not held back.
pub(super) fn updating(state: &AppState, id: &MachineId) -> Option<Response> {
    state
        .machines
        .is_updating(id)
        .then(|| ApiError::update_running(ALREADY_UPDATING).into_response())
}

/// A machine name as given (renaming, adding), without the spaces around it, or
/// `INVALID_NAME`.
pub(crate) fn machine_name(raw: &str) -> Result<String, ApiError> {
    let name = raw.trim();
    if (1..=NAME_MAX_CHARS).contains(&name.chars().count()) {
        Ok(name.to_string())
    } else {
        Err(ApiError::invalid_name())
    }
}

/// `GET /api/machines`: `{"machines": [...], "configHosts": [...]}`, the machines oldest first
/// and the `Host` names of the user's ssh config (for adding one), with the versions and
/// updates of PRD-35 (`update_api`). This machine is not on the list.
async fn list(State(state): State<Arc<AppState>>) -> Response {
    let machines = state.machines.list();
    let ssh = state.machines.ssh().clone();
    let config_hosts = match tokio::task::spawn_blocking(move || ssh.config_hosts()).await {
        Ok(hosts) => hosts,
        Err(e) => return state.internal("read the ssh config", e).into_response(),
    };
    Json(crate::update_api::machine_list(&state, machines, config_hosts).await).into_response()
}

/// The name in a rename's body; a missing or non-string one is `INVALID_NAME` too.
fn new_name(body: Result<Bytes, BytesRejection>) -> Result<String, ApiError> {
    let body = object(body)?;
    let raw = body
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(ApiError::invalid_name)?;
    machine_name(raw)
}

/// `PATCH /api/machines/{id}` with `{"name": "..."}`: that machine, renamed. Its connection is
/// not touched.
async fn rename(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    Path(id): Path<MachineId>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if let Err(resp) = browser_sign_in(auth) {
        return resp;
    }
    let name = match new_name(body) {
        Ok(name) => name,
        Err(e) => return e.into_response(),
    };
    if state.machines.row(&id).is_none() {
        return ApiError::machine_not_found().into_response();
    }
    let (row_id, row_name) = (id.clone(), name.clone());
    let written = state
        .db
        .call(move |c| {
            c.execute(
                "UPDATE machines SET name = ?1 WHERE id = ?2",
                params![row_name, row_id],
            )
        })
        .await;
    match written {
        Ok(0) => return ApiError::machine_not_found().into_response(),
        Ok(_) => {}
        Err(e) => return state.internal("rename a machine", e).into_response(),
    }
    state.machines.rename(&id, &name);
    state
        .sessions
        .publish("machine.renamed", None, json!({ "id": id, "name": name }));
    match state.machines.get(&id) {
        Some(view) => Json(view).into_response(),
        None => ApiError::machine_not_found().into_response(),
    }
}

/// `DELETE /api/machines/{id}`: takes the machine off this Hub only: its connection, its row
/// and its host key go; the remote Hub keeps running as it is.
async fn remove(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    Path(id): Path<MachineId>,
) -> Response {
    if let Err(resp) = browser_sign_in(auth) {
        return resp;
    }
    let Some(row) = state.machines.row(&id) else {
        return ApiError::machine_not_found().into_response();
    };
    if let Some(resp) = updating(&state, &id) {
        return resp;
    }
    // A connected machine says it went offline (`disconnected`) just before `machine.removed`.
    state.machines.disconnect(&id, Reason::Disconnected).await;
    let row_id = id.clone();
    let deleted = state
        .db
        .call(move |c| c.execute("DELETE FROM machines WHERE id = ?1", [row_id]))
        .await;
    match deleted {
        Ok(0) => return ApiError::machine_not_found().into_response(),
        Ok(_) => {}
        Err(e) => return state.internal("remove a machine", e).into_response(),
    }
    // The row is gone, so the machine is: a host key line left behind is only logged. Its
    // alias is never used again, so it cannot let anything in.
    if let Err(e) = state
        .machines
        .ssh()
        .forget_host_key(&row.host_key_alias)
        .await
    {
        state.log.error(&format!(
            "Couldn't forget the host key of machine {}: {e}",
            row.name
        ));
    }
    state.machines.remove(&id);
    state.sessions.publish(
        "machine.removed",
        None,
        json!({ "id": id, "name": row.name }),
    );
    StatusCode::NO_CONTENT.into_response()
}

/// The password of a reconnect's body: `{}` has none; `"password"` must be a non-empty string.
fn reconnect_password(body: Result<Bytes, BytesRejection>) -> Result<Option<Secret>, ApiError> {
    let mut body = object(body)?;
    match body.remove("password") {
        None => Ok(None),
        Some(Value::String(password)) if !password.is_empty() => Ok(Some(Secret::new(password))),
        Some(_) => Err(ApiError::bad_request(
            "\"password\" must be a non-empty string.",
        )),
    }
}

/// `POST /api/machines/{id}/connect` with `{}` or `{"password": "..."}`: `202 {}`, then the
/// machine connects in the background (see `machine.state`). With a password the hub's key is
/// put on the machine first, so the next connections need none.
async fn connect(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    Path(id): Path<MachineId>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if let Err(resp) = browser_sign_in(auth) {
        return resp;
    }
    if state.machines.row(&id).is_none() {
        return ApiError::machine_not_found().into_response();
    }
    if let Some(resp) = updating(&state, &id) {
        return resp;
    }
    let password = match reconnect_password(body) {
        Ok(password) => password,
        Err(e) => return e.into_response(),
    };
    let machines = state.machines.clone();
    tokio::spawn(async move {
        match password {
            Some(password) => machines.connect_with_password(&id, password).await,
            None => machines.connect(&id).await,
        }
    });
    (StatusCode::ACCEPTED, Json(json!({}))).into_response()
}

/// What a host key check (probe) that could not be made answers; `what` names it for the log
/// ("check the host key of machine x"). Nothing is trusted or changed.
pub(super) fn probe_failed(state: &AppState, what: &str, e: SshError) -> ApiError {
    if let SshError::Io(_) = e {
        return state.internal(what, e);
    }
    state.log.info(&format!("Couldn't {what}: {e}"));
    match e {
        SshError::Timeout => ApiError::timeout(),
        SshError::SshMissing => ApiError::ssh_missing(),
        // A jump host's key, which the user's own known_hosts must hold.
        SshError::HostKeyUnknown => ApiError::host_key_unknown(),
        _ => ApiError::unreachable(),
    }
}

/// `POST /api/machines/{id}/host-key/probe`: connects once to see the machine's host key, and
/// keeps what it found for [`accept_host_key`]: `{"probe", "fingerprint", "keyType"}`. Neither
/// connects the machine nor trusts the key.
async fn check_host_key(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    Path(id): Path<MachineId>,
) -> Response {
    if let Err(resp) = browser_sign_in(auth) {
        return resp;
    }
    let Some(row) = state.machines.row(&id) else {
        return ApiError::machine_not_found().into_response();
    };
    let what = format!("check the host key of machine {}", row.name);
    let target = match parse_target(&row.target) {
        Ok(target) => target,
        Err(e) => return probe_failed(&state, &what, e).into_response(),
    };
    let probe = match state.machines.ssh().probe(&target).await {
        Ok(probe) => probe,
        Err(e) => return probe_failed(&state, &what, e).into_response(),
    };
    let (fingerprint, key_type) = (probe.fingerprint.clone(), probe.key_type.clone());
    let probe_id = state.probes.put(Probed::new(probe, target, None, Some(id)));
    Json(json!({ "probe": probe_id, "fingerprint": fingerprint, "keyType": key_type }))
        .into_response()
}

/// `POST /api/machines/{id}/host-key` with `{"probe": "..."}`: the host key that check found
/// replaces the machine's (under a new alias), and the machine connects in the background.
/// Only a probe of this machine, younger than 10 minutes, will do.
async fn accept_host_key(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    Path(id): Path<MachineId>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if let Err(resp) = browser_sign_in(auth) {
        return resp;
    }
    let Some(row) = state.machines.row(&id) else {
        return ApiError::machine_not_found().into_response();
    };
    let probe_id = match object(body).and_then(|b| string_field(&b, "probe").map(str::to_string)) {
        Ok(probe_id) => probe_id,
        Err(e) => return e.into_response(),
    };
    let Some(probed) = state.probes.take(&probe_id) else {
        return ApiError::probe_expired().into_response();
    };
    if probed.machine.as_deref() != Some(id.as_str()) {
        // Still good for the machine it was made for.
        state.probes.put_back(probe_id, probed);
        return ApiError::probe_expired().into_response();
    }
    let ssh = state.machines.ssh();
    if let Err(e) = ssh.forget_host_key(&row.host_key_alias).await {
        return state.internal("forget a host key", e).into_response();
    }
    let pinned = match ssh.pin(&probed.probe).await {
        Ok(pinned) => pinned,
        Err(e) => return state.internal("pin a host key", e).into_response(),
    };
    let (row_id, alias) = (id.clone(), pinned.alias.clone());
    let written = state
        .db
        .call(move |c| {
            c.execute(
                "UPDATE machines SET host_key_alias = ?1 WHERE id = ?2",
                params![alias, row_id],
            )
        })
        .await;
    match written {
        Ok(0) => {
            // Removed meanwhile: its new key goes too.
            let _ = ssh.forget_host_key(&pinned.alias).await;
            return ApiError::machine_not_found().into_response();
        }
        Ok(_) => {}
        Err(e) => return state.internal("store a host key alias", e).into_response(),
    }
    state.machines.set_host_key_alias(&id, &pinned.alias);
    let machines = state.machines.clone();
    tokio::spawn(async move { machines.connect(&id).await });
    Json(json!({})).into_response()
}

/// `POST /api/machines/{id}/trust-build` with `{"build": "..."}`: the program that keeps the
/// machine offline as `unofficial` (its `heldBuild`) is the user's choice from now on, and the
/// machine connects in the background. Another program there is held again. `409 BUILD_CHANGED`
/// when that is no longer the one held.
async fn trust_build(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    Path(id): Path<MachineId>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if let Err(resp) = browser_sign_in(auth) {
        return resp;
    }
    let build = match object(body).and_then(|b| string_field(&b, "build").map(str::to_string)) {
        Ok(build) => build,
        Err(e) => return e.into_response(),
    };
    let Some(view) = state.machines.get(&id) else {
        return ApiError::machine_not_found().into_response();
    };
    if view.held_build.as_deref() != Some(build.as_str()) {
        return ApiError::build_changed().into_response();
    }
    let (row_id, stored) = (id.clone(), build.clone());
    let written = state
        .db
        .call(move |c| {
            c.execute(
                "UPDATE machines SET trusted_build = ?1 WHERE id = ?2",
                params![stored, row_id],
            )
        })
        .await;
    match written {
        Ok(0) => return ApiError::machine_not_found().into_response(),
        Ok(_) => {}
        Err(e) => return state.internal("store a machine's build", e).into_response(),
    }
    state.machines.set_trusted_build(&id, &build);
    let machines = state.machines.clone();
    tokio::spawn(async move { machines.connect(&id).await });
    (StatusCode::ACCEPTED, Json(json!({}))).into_response()
}
