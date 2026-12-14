//! `/api/machines*` (PRD-33 C5): the machine list, and managing the machines on it.

use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Extension, Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post};
use hub_ssh::Secret;
use rusqlite::params;
use serde_json::{Value, json};

use super::{MachineId, Reason};
use crate::auth::Auth;
use crate::body::object;
use crate::error::ApiError;
use crate::lock::browser_sign_in;
use crate::server::AppState;

#[cfg(test)]
mod tests;

pub const MACHINES_PATH: &str = "/api/machines";
pub const MACHINE_PATH: &str = "/api/machines/{id}";
pub const CONNECT_PATH: &str = "/api/machines/{id}/connect";

/// A machine name is 1 to this many characters (Unicode scalar values), without the spaces
/// around it.
const NAME_MAX_CHARS: usize = 40;

pub(crate) fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route(MACHINES_PATH, get(list))
        .route(MACHINE_PATH, patch(rename).delete(remove))
        .route(CONNECT_PATH, post(connect))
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
