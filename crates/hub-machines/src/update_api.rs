//! Updating hubs from the browser (PRD-35 C4): which machines have a newer version, the update
//! batch, `POST /api/update`, and `POST /api/update/check` (PRD-61).
//!
//! A remote machine is updated only by a hub at least as new (decision 10), so a batch with
//! remote machines updates this machine first when it is behind. That update stops the core
//! that took the request, and a new core starts: what is left of the batch cannot live in this
//! core's memory or in the browser, which may be closed by then. It goes in `update-plan.json`
//! before the update begins (ADR-35-3), and the next core carries it on:
//!
//! 1. it waits until it has taken over the update's result from the file the update left;
//! 2. no result or `failed`: the plan is dropped and the remote machines are left alone;
//! 3. `done` or `up_to_date`: it waits until the connection the core's start tried for each
//!    machine has ended (a machine still connecting would otherwise count as not connected);
//!    then each connected one updates, the others get a failed result, and the plan goes.
//!
//! An update that finds this machine up to date does not stop the core, so the same core goes
//! on with the remote machines as soon as it has that result.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use axum::Json;
use axum::Router;
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Extension, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use hub_base::API_VERSION;
use hub_base::auth::Auth;
use hub_base::body::object;
use hub_base::error::ApiError;
use hub_base::lock::browser_sign_in;
use hub_base::log::Log;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tokio::time::Instant;

use crate::MachinesState;
use crate::errors;
use crate::machines::{MachineId, MachineState, MachineView, UpdateRefused, update_data};
use crate::self_update::{ALREADY_UPDATING, Begin, UpdateResult};

#[cfg(test)]
mod tests;

pub const UPDATE_PATH: &str = "/api/update";
pub const CHECK_PATH: &str = "/api/update/check";

/// The result of a machine that was to be updated after this one but was not connected.
pub const NOT_CONNECTED: &str = "This machine was not connected after the local update.";

pub(crate) fn routes() -> Router<MachinesState> {
    Router::new()
        .route(UPDATE_PATH, post(update))
        .route(CHECK_PATH, post(check))
}

/// What one `POST /api/update` set out to update.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Batch {
    pub id: String,
    pub local: bool,
    pub machines: Vec<MachineId>,
    /// The remote machines' updates were started, or given up on with this machine's: from
    /// then on, a machine of the batch without an update has none to come (its connection was
    /// lost while it ran, PRD-35 decision 19). Before, it waits for this machine's update.
    pub started: bool,
}

#[derive(Default)]
struct Kept {
    batch: Option<Batch>,
    /// The results of machines whose update could not be started; `Machines` has none for
    /// them. Each goes when the machine's next update starts.
    not_started: HashMap<MachineId, UpdateResult>,
    /// The batch whose machines wait for this machine's update; its plan file is on disk.
    waiting: Option<Waiting>,
}

struct Waiting {
    plan: Plan,
    /// Read from the plan file when this core started: carried on by [`carry_on`], not by
    /// [`follow_local`].
    after_restart: bool,
}

/// The update batch and what goes with it, kept in memory.
#[derive(Default)]
pub(crate) struct Updates {
    state: Mutex<Kept>,
    /// Held through a whole `POST /api/update`: two of them must not both pass the checks.
    gate: tokio::sync::Mutex<()>,
}

impl Updates {
    /// With the batch the core before this one left in `plan`.
    pub(crate) fn new(plan: Option<Plan>) -> Updates {
        let updates = Updates::default();
        if let Some(plan) = plan {
            let mut kept = updates.state();
            kept.batch = Some(Batch {
                id: plan.batch.clone(),
                local: true,
                machines: plan.machines.clone(),
                started: false,
            });
            kept.waiting = Some(Waiting {
                plan,
                after_restart: true,
            });
        }
        updates
    }

    fn state(&self) -> MutexGuard<'_, Kept> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(crate) fn batch(&self) -> Option<Batch> {
        self.state().batch.clone()
    }

    /// The plan of batch `id` was carried out (or dropped): its machines no longer wait.
    pub(crate) fn plan_ended(&self, id: &str) {
        if let Some(batch) = self.state().batch.as_mut().filter(|b| b.id == id) {
            batch.started = true;
        }
    }
}

/// `update-plan.json`: the machines of batch `batch` still to update once this machine is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Plan {
    pub batch: String,
    pub machines: Vec<MachineId>,
}

pub(crate) const PLAN_FILE: &str = "update-plan.json";

fn plan_path(data_dir: &Path) -> PathBuf {
    data_dir.join(PLAN_FILE)
}

/// Written whole or not at all: a core stopped halfway must not leave half a plan.
async fn write_plan(data_dir: &Path, plan: &Plan) -> io::Result<()> {
    let bytes = serde_json::to_vec(plan).map_err(io::Error::other)?;
    let file = plan_path(data_dir);
    let tmp = data_dir.join(format!("{PLAN_FILE}.{}.tmp", std::process::id()));
    tokio::fs::write(&tmp, bytes).await?;
    if let Err(e) = tokio::fs::rename(&tmp, &file).await {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(e);
    }
    Ok(())
}

async fn remove_plan(state: &MachinesState) {
    match tokio::fs::remove_file(plan_path(&state.config.data_dir)).await {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => state
            .log
            .error(&format!("Couldn't delete {PLAN_FILE}: {e}")),
    }
}

/// The id `machine.update` gives this machine.
const LOCAL: &str = "local";

/// Says every change of this machine's update with `machine.update` (whoever began it, and
/// what the core took over from the one before it), and carries on the batch that waits for
/// it. Ends when the server stops.
pub(crate) fn follow_local(state: MachinesState) {
    let mut changes = state.self_update.subscribe();
    let mut closing = state.closing.clone();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                changed = changes.changed() => if changed.is_err() { return },
                _ = closing.wait_for(|closing| *closing) => return,
            }
            let Some(result) = changes.borrow_and_update().clone() else {
                continue;
            };
            state
                .machines
                .publish("machine.update", update_data(LOCAL, &result));
            local_ended(&state, &result).await;
        }
    });
}

/// This machine's update in this core has `result`. `Done` means this core is about to be
/// stopped: the next one carries on from the plan.
async fn local_ended(state: &MachinesState, result: &UpdateResult) {
    let carry_on = match result {
        UpdateResult::UpToDate { .. } => true,
        UpdateResult::Failed { .. } => false,
        UpdateResult::Running | UpdateResult::Done { .. } => return,
    };
    let _gate = state.updates.gate.lock().await;
    // A `POST /api/update` that got the gate first may have begun the next update, with a plan
    // of its own: this result is not that one's.
    if state.self_update.current().as_ref() != Some(result) {
        return;
    }
    let taken = state
        .updates
        .state()
        .waiting
        .take_if(|waiting| !waiting.after_restart);
    let Some(Waiting { plan, .. }) = taken else {
        return;
    };
    remove_plan(state).await;
    if carry_on {
        start_remotes(state, &plan.machines);
    }
    state.updates.plan_ended(&plan.batch);
}

/// How a machine's last update stands, as the list shows it.
fn update_of(state: &MachinesState, id: &MachineId) -> Option<UpdateResult> {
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
async fn latest(state: &MachinesState) -> Option<String> {
    let updater = state.self_update.updater().clone();
    tokio::task::spawn_blocking(move || updater.latest())
        .await
        .ok()
        .flatten()
}

/// The body of `GET /api/machines`: the PRD-33 list with the versions and updates added. They
/// stay out of `MachineView` so `machine.state` does not carry them.
pub(crate) async fn machine_list(
    state: &MachinesState,
    views: Vec<MachineView>,
    config_hosts: Vec<String>,
) -> Value {
    let latest = latest(state).await;
    let is_newer = |a: &str, b: &str| state.self_update.updater().is_newer(a, b);
    let version = state.base_hooks.version();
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
fn not_started(state: &MachinesState, id: &MachineId, message: &str) {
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
fn start_remotes(state: &MachinesState, ids: &[MachineId]) {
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

/// `POST /api/update/check`: looks for the latest release now instead of at the next regular
/// check; 204 once done, also when it failed (`GET /api/machines` then has what was found last).
/// Only a signed-in browser.
async fn check(State(state): State<MachinesState>, auth: Option<Extension<Auth>>) -> Response {
    if let Err(resp) = browser_sign_in(auth) {
        return resp;
    }
    let updater = state.self_update.updater().clone();
    match tokio::task::spawn_blocking(move || updater.check()).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => state.internal("check for a new version", e).into_response(),
    }
}

/// `POST /api/update` with `{"local": false, "machines": ["01J…"]}`: 202 with what is updated,
/// `{"local": true, "machines": [...]}`. Only a signed-in browser.
async fn update(
    State(state): State<MachinesState>,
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
        return errors::nothing_to_update().into_response();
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
            let is_newer = |a: &str, b: &str| state.self_update.updater().is_newer(a, b);
            local_has_update(state.base_hooks.version(), latest.as_deref(), &is_newer)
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
        return errors::update_running(ALREADY_UPDATING).into_response();
    }
    let batch = Batch {
        id: ulid::Ulid::new().to_string(),
        local,
        machines: wanted.machines,
        // A batch without this machine starts its remote machines at once, below.
        started: !local,
    };
    if local {
        return start_local(&state, batch).await;
    }
    start_remotes(&state, &batch.machines);
    let answer = json!({ "local": batch.local, "machines": batch.machines });
    state.updates.state().batch = Some(batch);
    (StatusCode::ACCEPTED, Json(answer)).into_response()
}

/// Updates this machine first; the batch's machines wait in the plan. Called with the gate held.
async fn start_local(state: &MachinesState, batch: Batch) -> Response {
    let plan = Plan {
        batch: batch.id.clone(),
        machines: batch.machines.clone(),
    };
    // Before `begin`: from then on this core may be stopped at any moment.
    if let Err(e) = write_plan(&state.config.data_dir, &plan).await {
        return state
            .internal(&format!("write {PLAN_FILE}"), e)
            .into_response();
    }
    let refused = match state.self_update.begin().await {
        Begin::Started => {
            let mut kept = state.updates.state();
            kept.waiting = Some(Waiting {
                plan,
                after_restart: false,
            });
            kept.batch = Some(batch.clone());
            let answer = json!({ "local": true, "machines": batch.machines });
            return (StatusCode::ACCEPTED, Json(answer)).into_response();
        }
        Begin::Running => errors::update_running(ALREADY_UPDATING),
        Begin::Busy(message) => errors::update_running(message),
        Begin::Other(message) => errors::update_start_failed(message),
    };
    // The plan written over was that of a batch still waiting, if any.
    let waiting = state
        .updates
        .state()
        .waiting
        .as_ref()
        .map(|w| w.plan.clone());
    match waiting {
        Some(waiting) => {
            if let Err(e) = write_plan(&state.config.data_dir, &waiting).await {
                state
                    .log
                    .error(&format!("Couldn't write {PLAN_FILE} again: {e}"));
            }
        }
        None => remove_plan(state).await,
    }
    refused.into_response()
}

/// How long the machines of a plan may take to connect after a restart before the ones not
/// connected are given up on. Their connections end well before (`START_WAIT` and the ssh
/// timeouts); this only keeps a machine that never tries from holding the rest back forever.
const SETTLE_WITHIN: Duration = Duration::from_secs(300);
const SETTLE_POLL: Duration = Duration::from_millis(200);

/// The plan file a core before this one left, read when this core starts. One that cannot be
/// read is deleted (ADR-35-3: a plan that does not fit is dropped).
pub(crate) fn read_plan(data_dir: &Path, log: &Log) -> Option<Plan> {
    let file = plan_path(data_dir);
    let text = match std::fs::read(&file) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
        Err(e) => {
            log.error(&format!("Couldn't read {PLAN_FILE}: {e}"));
            return None;
        }
    };
    match serde_json::from_slice(&text) {
        Ok(plan) => Some(plan),
        Err(e) => {
            log.error(&format!(
                "Dropped {PLAN_FILE}, which could not be read: {e}"
            ));
            let _ = std::fs::remove_file(&file);
            None
        }
    }
}

/// Carries on the batch of `plan` after this core started: once the update the core before
/// this one began has its result here, and the machines have connected. Ends when the server
/// stops.
pub(crate) fn carry_on(state: MachinesState, plan: Plan) {
    let mut closing = state.closing.clone();
    tokio::spawn(async move {
        tokio::select! {
            () = carry_on_plan(&state, plan) => {}
            _ = closing.wait_for(|closing| *closing) => {}
        }
    });
}

async fn carry_on_plan(state: &MachinesState, plan: Plan) {
    state.self_update.taken_over().await;
    if let Some(hold) = state.hooks.carry_on_hold() {
        hold.notified().await;
    }
    let mut changes = state.self_update.subscribe();
    let result = loop {
        match state.self_update.current() {
            Some(UpdateResult::Running) => {
                if changes.changed().await.is_err() {
                    return;
                }
            }
            result => break result,
        }
    };
    let go_on = matches!(
        result,
        Some(UpdateResult::Done { .. } | UpdateResult::UpToDate { .. })
    );
    if go_on {
        settle(state, &plan.machines).await;
    }
    let _gate = state.updates.gate.lock().await;
    // A batch begun meanwhile wrote a plan of its own.
    let ours = state
        .updates
        .state()
        .waiting
        .take_if(|waiting| waiting.after_restart && waiting.plan == plan)
        .is_some();
    if !ours {
        return;
    }
    remove_plan(state).await;
    if go_on {
        start_remotes(state, &plan.machines);
    }
    state.updates.plan_ended(&plan.batch);
}

/// Waits until the connection each machine's core start tried has ended: connected, offline
/// with a reason, or off the list.
async fn settle(state: &MachinesState, ids: &[MachineId]) {
    let settled = |id: &MachineId| match state.machines.get(id) {
        None => true,
        Some(view) => match view.state {
            MachineState::Connected => true,
            MachineState::Offline => view.reason.is_some(),
            MachineState::Connecting => false,
        },
    };
    let deadline = Instant::now() + SETTLE_WITHIN;
    while !ids.iter().all(settled) && Instant::now() < deadline {
        tokio::time::sleep(SETTLE_POLL).await;
    }
}
