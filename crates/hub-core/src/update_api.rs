//! Updating hubs from the browser (PRD-35 C4): which machines have a newer version, the update
//! batch, and `POST /api/update`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use axum::Json;
use axum::Router;
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Extension, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::API_VERSION;
use crate::auth::Auth;
use crate::body::object;
use crate::error::ApiError;
use crate::lock::browser_sign_in;
use crate::machines::{MachineId, MachineState, MachineView, UpdateRefused, update_data};
use crate::self_update::{ALREADY_UPDATING, UpdateResult};
use crate::server::AppState;

#[cfg(test)]
mod tests;

pub const UPDATE_PATH: &str = "/api/update";

/// The result of a machine that was to be updated after this one but was not connected.
pub const NOT_CONNECTED: &str = "This machine was not connected after the local update.";

pub(crate) fn routes() -> Router<Arc<AppState>> {
    Router::new().route(UPDATE_PATH, post(update))
}

/// What one `POST /api/update` set out to update.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Batch {
    pub id: String,
    pub local: bool,
    pub machines: Vec<MachineId>,
}

#[derive(Default)]
struct Kept {
    batch: Option<Batch>,
    /// The results of machines whose update could not be started; `Machines` has none for
    /// them. Each goes when the machine's next update starts.
    not_started: HashMap<MachineId, UpdateResult>,
}

/// The update batch and what goes with it, kept in memory.
#[derive(Default)]
pub(crate) struct Updates {
    state: Mutex<Kept>,
    /// Held through a whole `POST /api/update`: two of them must not both pass the checks.
    gate: tokio::sync::Mutex<()>,
}

impl Updates {
    fn state(&self) -> MutexGuard<'_, Kept> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(crate) fn batch(&self) -> Option<Batch> {
        self.state().batch.clone()
    }
}

/// How a machine's last update stands, as the list shows it.
fn update_of(state: &AppState, id: &MachineId) -> Option<UpdateResult> {
    state
        .machines
        .update_of(id)
        .or_else(|| state.updates.state().not_started.get(id).cloned())
}

/// Whether this machine is behind `latest`; never without one.
pub(crate) fn local_has_update(
    version: &str,
    latest: Option<&str>,
    is_newer: &dyn Fn(&str, &str) -> bool,
) -> bool {
    latest.is_some_and(|latest| is_newer(latest, version))
}

/// `(hasUpdate, newerThanLocal)` of a machine: its version against `latest` and against this
/// machine's. Only a connected machine's version counts; one remembered from an earlier
/// connection may be out of date.
pub(crate) fn machine_flags(
    view: &MachineView,
    version: &str,
    latest: Option<&str>,
    is_newer: &dyn Fn(&str, &str) -> bool,
) -> (bool, bool) {
    let remote = match (&view.state, &view.remote_version) {
        (MachineState::Connected, Some(remote)) => remote.as_str(),
        _ => return (false, false),
    };
    (
        latest.is_some_and(|latest| is_newer(latest, remote)),
        is_newer(remote, version),
    )
}

/// The latest version this machine knows of; reading it may touch the disk.
async fn latest(state: &AppState) -> Option<String> {
    let updater = state.config.updater.clone();
    tokio::task::spawn_blocking(move || updater.latest())
        .await
        .ok()
        .flatten()
}

/// The body of `GET /api/machines`: the PRD-33 list with the versions and updates added. They
/// stay out of `MachineView` so `machine.state` does not carry them.
pub(crate) async fn machine_list(
    state: &AppState,
    views: Vec<MachineView>,
    config_hosts: Vec<String>,
) -> Value {
    let latest = latest(state).await;
    let is_newer = |a: &str, b: &str| state.config.updater.is_newer(a, b);
    let version = state.config.hooks.version();
    let latest_ref = latest.as_deref();
    let machines: Vec<Value> = views
        .into_iter()
        .map(|view| {
            let (has_update, newer_than_local) =
                machine_flags(&view, version, latest_ref, &is_newer);
            let update = update_of(state, &view.id);
            let mut fields = match serde_json::to_value(&view) {
                Ok(Value::Object(fields)) => fields,
                _ => Map::new(),
            };
            fields.insert("update".to_string(), json!(update));
            fields.insert("hasUpdate".to_string(), json!(has_update));
            fields.insert("newerThanLocal".to_string(), json!(newer_than_local));
            Value::Object(fields)
        })
        .collect();
    json!({
        "latest": latest,
        "local": {
            "version": version,
            "api": API_VERSION,
            "update": state.self_update.current(),
            "hasUpdate": local_has_update(version, latest_ref, &is_newer),
        },
        "machines": machines,
        "batch": state.updates.batch(),
        "configHosts": config_hosts,
    })
}

/// A `POST /api/update` body: `local` and `machines` may be left out.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Wanted {
    pub local: bool,
    /// Each id once, in the order first given.
    pub machines: Vec<MachineId>,
}

pub(crate) fn wanted(body: Result<Bytes, BytesRejection>) -> Result<Wanted, ApiError> {
    let body = object(body)?;
    let local = match body.get("local") {
        None => false,
        Some(Value::Bool(local)) => *local,
        Some(_) => return Err(ApiError::bad_request("\"local\" must be true or false.")),
    };
    let given = match body.get("machines") {
        None => Vec::new(),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| item.as_str().map(str::to_string))
            .collect::<Option<Vec<_>>>()
            .ok_or_else(machines_not_strings)?,
        Some(_) => return Err(machines_not_strings()),
    };
    let mut machines: Vec<MachineId> = Vec::with_capacity(given.len());
    for id in given {
        if !machines.contains(&id) {
            machines.push(id);
        }
    }
    Ok(Wanted { local, machines })
}

fn machines_not_strings() -> ApiError {
    ApiError::bad_request("\"machines\" must be a list of machine ids.")
}

/// Keeps a result for a machine whose update could not start, and says so as `Machines` says
/// its own.
fn not_started(state: &AppState, id: &MachineId, message: &str) {
    let result = UpdateResult::failed(message);
    state
        .updates
        .state()
        .not_started
        .insert(id.clone(), result.clone());
    state
        .machines
        .publish("machine.update", update_data(id, &result));
}

/// Starts updating each machine, all at once; one that cannot start gets a result saying why.
fn start_remotes(state: &AppState, ids: &[MachineId]) {
    for id in ids {
        match state.machines.update(id) {
            Ok(()) => {
                state.updates.state().not_started.remove(id);
            }
            Err(UpdateRefused::NotFound) => {
                not_started(state, id, &ApiError::machine_not_found().message);
            }
            Err(UpdateRefused::Offline) => not_started(state, id, NOT_CONNECTED),
            Err(UpdateRefused::Running) => not_started(state, id, ALREADY_UPDATING),
        }
    }
}

/// `POST /api/update` with `{"local": false, "machines": ["01J…"]}`: 202 with what is updated,
/// `{"local": true, "machines": [...]}`. Only a signed-in browser.
async fn update(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if let Err(resp) = browser_sign_in(auth) {
        return resp;
    }
    let wanted = match wanted(body) {
        Ok(wanted) => wanted,
        Err(e) => return e.into_response(),
    };
    if !wanted.local && wanted.machines.is_empty() {
        return ApiError::nothing_to_update().into_response();
    }
    let _gate = state.updates.gate.lock().await;
    for id in &wanted.machines {
        match state.machines.get(id) {
            None => return ApiError::machine_not_found().into_response(),
            Some(view) if view.state != MachineState::Connected => {
                return ApiError::machine_offline().into_response();
            }
            Some(_) => {}
        }
    }
    // Decision 10: a remote machine is updated only by a hub at least as new.
    let local = wanted.local
        || (!wanted.machines.is_empty() && {
            let latest = latest(&state).await;
            let is_newer = |a: &str, b: &str| state.config.updater.is_newer(a, b);
            local_has_update(state.config.hooks.version(), latest.as_deref(), &is_newer)
        });
    if state.self_update.current() == Some(UpdateResult::Running)
        || wanted.machines.iter().any(|id| state.machines.is_updating(id))
        // This core restarts with its update, which ends every forward an update runs through.
        || (local
            && state
                .machines
                .list()
                .iter()
                .any(|m| state.machines.is_updating(&m.id)))
    {
        return ApiError::update_running(ALREADY_UPDATING).into_response();
    }
    let batch = Batch {
        id: ulid::Ulid::new().to_string(),
        local,
        machines: wanted.machines,
    };
    if local {
        return ApiError::internal().into_response();
    }
    start_remotes(&state, &batch.machines);
    let answer = json!({ "local": batch.local, "machines": batch.machines });
    state.updates.state().batch = Some(batch);
    (StatusCode::ACCEPTED, Json(answer)).into_response()
}
