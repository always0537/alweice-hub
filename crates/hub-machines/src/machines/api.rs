use axum::Json;
use axum::Router;
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Extension, Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post};
use hub_base::auth::Auth;
use hub_base::body::{object, string_field};
use hub_base::error::ApiError;
use hub_base::lock::browser_sign_in;
use hub_ssh::{Secret, SshError, parse_target};
use rusqlite::params;
use serde_json::{Value, json};

use super::probes::Probed;
use super::{MachineId, Needs, Reason, script};
use crate::MachinesState;
use crate::errors;
use crate::self_update::ALREADY_UPDATING;

#[cfg(test)]
mod tests;

pub const MACHINES_PATH: &str = "/api/machines";
pub const MACHINE_PATH: &str = "/api/machines/{id}";
pub const CONNECT_PATH: &str = "/api/machines/{id}/connect";
pub const HOST_KEY_PROBE_PATH: &str = "/api/machines/{id}/host-key/probe";
pub const HOST_KEY_PATH: &str = "/api/machines/{id}/host-key";
pub const TRUST_BUILD_PATH: &str = "/api/machines/{id}/trust-build";
pub const SCRIPT_PATH: &str = "/api/machines/{id}/script";

const NAME_MAX_CHARS: usize = 40;

pub(crate) fn routes() -> Router<MachinesState> {
    Router::new()
        .route(MACHINES_PATH, get(list).post(super::add::add))
        .route(MACHINE_PATH, patch(rename).delete(remove))
        .route(CONNECT_PATH, post(connect))
        .route(HOST_KEY_PROBE_PATH, post(check_host_key))
        .route(HOST_KEY_PATH, post(accept_host_key))
        .route(TRUST_BUILD_PATH, post(trust_build))
        .route(SCRIPT_PATH, get(connect_script).put(set_connect_script))
        .merge(super::add::routes())
}

pub(super) fn updating(state: &MachinesState, id: &MachineId) -> Option<Response> {
    state
        .machines
        .is_updating(id)
        .then(|| errors::update_running(ALREADY_UPDATING).into_response())
}

pub(crate) fn machine_name(raw: &str) -> Result<String, ApiError> {
    let name = raw.trim();
    if (1..=NAME_MAX_CHARS).contains(&name.chars().count()) {
        Ok(name.to_string())
    } else {
        Err(errors::invalid_name())
    }
}

async fn list(State(state): State<MachinesState>) -> Response {
    let machines = state.machines.list();
    let ssh = state.machines.ssh().clone();
    let config_hosts = match tokio::task::spawn_blocking(move || ssh.config_hosts()).await {
        Ok(hosts) => hosts,
        Err(e) => return state.internal("read the ssh config", e).into_response(),
    };
    Json(crate::update_api::machine_list(&state, machines, config_hosts).await).into_response()
}

fn new_name(body: Result<Bytes, BytesRejection>) -> Result<String, ApiError> {
    let body = object(body)?;
    let raw = body
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(errors::invalid_name)?;
    machine_name(raw)
}

async fn rename(
    State(state): State<MachinesState>,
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
        .bus
        .publish("machine.renamed", None, json!({ "id": id, "name": name }));
    match state.machines.get(&id) {
        Some(view) => Json(view).into_response(),
        None => ApiError::machine_not_found().into_response(),
    }
}

async fn remove(
    State(state): State<MachinesState>,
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
    state.machines.disconnect(&id, Reason::Disconnected).await;
    match state.machines.launches().delete_machine(&id).await {
        Ok(0) => return ApiError::machine_not_found().into_response(),
        Ok(_) => {}
        Err(e) => return state.internal("remove a machine", e).into_response(),
    }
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
    state.bus.publish(
        "machine.removed",
        None,
        json!({ "id": id, "name": row.name }),
    );
    StatusCode::NO_CONTENT.into_response()
}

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

async fn connect(
    State(state): State<MachinesState>,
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
            None => {
                machines.reach(&id, Needs::User).await;
            }
        }
    });
    (StatusCode::ACCEPTED, Json(json!({}))).into_response()
}

fn told_script(state: &MachinesState, id: &MachineId) -> Response {
    match state.machines.connect_script(id) {
        Some(script) => ([(header::CACHE_CONTROL, "no-store")], Json(script)).into_response(),
        None => ApiError::machine_not_found().into_response(),
    }
}

async fn connect_script(
    State(state): State<MachinesState>,
    auth: Option<Extension<Auth>>,
    Path(id): Path<MachineId>,
) -> Response {
    match browser_sign_in(auth) {
        Ok(_) => told_script(&state, &id),
        Err(resp) => resp,
    }
}

fn new_script(body: Result<Bytes, BytesRejection>) -> Result<String, ApiError> {
    match object(body)?.remove("script") {
        Some(Value::String(script)) => Ok(script),
        Some(Value::Null) => Ok(String::new()),
        _ => Err(ApiError::bad_request(
            "\"script\" must be a string or null.",
        )),
    }
}

async fn set_connect_script(
    State(state): State<MachinesState>,
    auth: Option<Extension<Auth>>,
    Path(id): Path<MachineId>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if let Err(resp) = browser_sign_in(auth) {
        return resp;
    }
    let raw = match new_script(body) {
        Ok(raw) => raw,
        Err(e) => return e.into_response(),
    };
    if state.machines.row(&id).is_none() {
        return ApiError::machine_not_found().into_response();
    }
    let search_path = script::search_path(&state.config);
    let checking = move || script::checked(&raw, search_path.as_deref());
    let script = match tokio::task::spawn_blocking(checking).await {
        Ok(Ok(script)) => script,
        Ok(Err(why)) => return errors::invalid_script(why).into_response(),
        Err(e) => return state.internal("check a script", e).into_response(),
    };
    match script::store_script(&state.db, &id, script.clone()).await {
        Ok(0) => return ApiError::machine_not_found().into_response(),
        Ok(_) => {}
        Err(e) => return state.internal("store a script", e).into_response(),
    }
    state.machines.set_connect_script(&id, script);
    told_script(&state, &id)
}

pub(super) fn probe_failed(state: &MachinesState, what: &str, e: SshError) -> ApiError {
    if let SshError::Io(_) = e {
        return state.internal(what, e);
    }
    state.log.info(&format!("Couldn't {what}: {e}"));
    match e {
        SshError::Timeout => errors::timeout(),
        SshError::SshMissing => errors::ssh_missing(),
        // A jump host's key, which the user's own known_hosts must hold.
        SshError::HostKeyUnknown => errors::host_key_unknown(),
        _ => errors::unreachable(),
    }
}

async fn check_host_key(
    State(state): State<MachinesState>,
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

async fn accept_host_key(
    State(state): State<MachinesState>,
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
        return errors::probe_expired().into_response();
    };
    if probed.machine.as_deref() != Some(id.as_str()) {
        state.probes.put_back(probe_id, probed);
        return errors::probe_expired().into_response();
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

async fn trust_build(
    State(state): State<MachinesState>,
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
        return errors::build_changed().into_response();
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
