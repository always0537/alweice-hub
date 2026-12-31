use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use async_trait::async_trait;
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
use hub_base::body::{object, string_field};
use hub_base::error::ApiError;
use hub_base::lock::browser_sign_in;
use hub_base::log::Log;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::watch;
use tokio::time::Instant;

use crate::MachinesState;
use crate::errors;
use crate::machines::{
    MachineId, MachineState, MachineView, Machines, NotPressed, UpdateRefused, update_data,
};
use crate::push;
use crate::self_update::{
    self, ALREADY_UPDATING, AroundTheInstall, AskedBy, Begin, Button, Change, SelfUpdate,
    UpdateResult, Updater,
};

#[cfg(test)]
mod tests;

pub const UPDATE_PATH: &str = "/api/update";
pub const CHECK_PATH: &str = "/api/update/check";
pub const NOW_PATH: &str = "/api/update/now";
pub const CANCEL_PATH: &str = "/api/update/cancel";

pub const NOT_CONNECTED: &str = "This machine was not connected after the local update.";

pub(crate) fn routes() -> Router<MachinesState> {
    Router::new()
        .route(UPDATE_PATH, post(update))
        .route(CHECK_PATH, post(check))
        .route(NOW_PATH, post(now))
        .route(CANCEL_PATH, post(cancel))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Batch {
    pub id: String,
    pub local: bool,
    pub machines: Vec<MachineId>,
    pub started: bool,
}

#[derive(Default)]
struct Kept {
    batch: Option<Batch>,
    not_started: HashMap<MachineId, UpdateResult>,
    waiting: Option<Waiting>,
}

struct Waiting {
    plan: Plan,
    after_restart: bool,
}

#[derive(Default)]
pub(crate) struct Updates {
    state: Mutex<Kept>,
    gate: tokio::sync::Mutex<()>,
}

impl Updates {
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

    fn wait_with(&self, batch: Batch) {
        let mut kept = self.state();
        kept.waiting = Some(Waiting {
            plan: Plan {
                batch: batch.id.clone(),
                machines: batch.machines.clone(),
            },
            after_restart: false,
        });
        kept.batch = Some(batch);
    }

    fn join(&self, machines: &[MachineId]) {
        let plan = self.plan().unwrap_or_else(|| Plan {
            batch: ulid::Ulid::new().to_string(),
            machines: Vec::new(),
        });
        let new = machines.iter().filter(|id| !plan.machines.contains(id));
        let machines = plan.machines.iter().chain(new).cloned().collect();
        self.wait_with(Batch {
            id: plan.batch,
            local: true,
            machines,
            started: false,
        });
    }

    fn plan(&self) -> Option<Plan> {
        let kept = self.state();
        let waiting = kept.waiting.as_ref()?;
        (!waiting.after_restart).then(|| waiting.plan.clone())
    }

    pub(crate) fn plan_ended(&self, id: &str) {
        if let Some(batch) = self.state().batch.as_mut().filter(|b| b.id == id) {
            batch.started = true;
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Plan {
    pub batch: String,
    pub machines: Vec<MachineId>,
}

pub(crate) const PLAN_FILE: &str = "update-plan.json";

fn plan_path(data_dir: &Path) -> PathBuf {
    data_dir.join(PLAN_FILE)
}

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

struct RestOfTheBatch {
    machines: Arc<Machines>,
    updates: Arc<Updates>,
    data_dir: PathBuf,
}

#[async_trait]
impl AroundTheInstall for RestOfTheBatch {
    fn held_by(&self) -> Option<MachineId> {
        self.machines.one_that_installs()
    }

    fn changes(&self) -> watch::Receiver<()> {
        self.machines.changes()
    }

    async fn before(&self) -> Result<(), String> {
        let _gate = self.updates.gate.lock().await;
        let Some(plan) = self.updates.plan() else {
            return Ok(());
        };
        let written = write_plan(&self.data_dir, &plan).await;
        written.map_err(|e| format!("Couldn't write {PLAN_FILE}: {e}"))
    }
}

pub(crate) fn self_update(
    updater: Arc<dyn Updater>,
    machines: Arc<Machines>,
    updates: Arc<Updates>,
    data_dir: &Path,
) -> Arc<SelfUpdate> {
    let data_dir = data_dir.to_path_buf();
    let around = RestOfTheBatch {
        machines,
        updates,
        data_dir,
    };
    Arc::new(SelfUpdate::new(updater, Arc::new(around)))
}

const LOCAL: &str = "local";

pub(crate) fn follow_local(state: MachinesState) {
    let mut changes = state.self_update.changes();
    let mut closing = state.closing.clone();
    tokio::spawn(async move {
        loop {
            let Change { update, by } = tokio::select! {
                change = changes.recv() => match change {
                    Ok(change) => change,
                    Err(RecvError::Lagged(_)) => continue,
                    Err(RecvError::Closed) => return,
                },
                _ = closing.wait_for(|closing| *closing) => return,
            };
            state
                .machines
                .publish("machine.update", update_data(LOCAL, &update));
            if by == AskedBy::Web {
                push::updates::tell(&state.push, None, &update).await;
            }
            if !update.is_followed() {
                local_ended(&state, &update).await;
            }
        }
    });
}

async fn local_ended(state: &MachinesState, result: &UpdateResult) {
    let _gate = state.updates.gate.lock().await;
    if state.self_update.current().as_ref() == Some(result) {
        end_the_wait_of_the_batch(state).await;
    }
}

async fn end_the_wait_of_the_batch(state: &MachinesState) {
    let ended = match state.self_update.current() {
        Some(
            ended @ (UpdateResult::UpToDate { .. }
            | UpdateResult::Failed { .. }
            | UpdateResult::Canceled),
        ) => ended,
        _ => return,
    };
    let taken = state
        .updates
        .state()
        .waiting
        .take_if(|waiting| !waiting.after_restart);
    let Some(Waiting { plan, .. }) = taken else {
        return;
    };
    remove_plan(state).await;
    match ended {
        UpdateResult::UpToDate { .. } => start_remotes(state, &plan.machines),
        UpdateResult::Canceled => cancel_remotes(state, &plan.machines),
        _ => {}
    }
    state.updates.plan_ended(&plan.batch);
}

fn update_of(state: &MachinesState, id: &MachineId) -> Option<UpdateResult> {
    state
        .machines
        .update_of(id)
        .or_else(|| state.updates.state().not_started.get(id).cloned())
}

pub(crate) fn local_has_update(
    version: &str,
    latest: Option<&str>,
    is_newer: &dyn Fn(&str, &str) -> bool,
) -> bool {
    latest.is_some_and(|latest| is_newer(latest, version))
}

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

async fn latest(state: &MachinesState) -> Option<String> {
    let updater = state.self_update.updater().clone();
    tokio::task::spawn_blocking(move || updater.latest())
        .await
        .ok()
        .flatten()
}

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

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Wanted {
    pub local: bool,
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

fn cancel_remotes(state: &MachinesState, ids: &[MachineId]) {
    for id in ids {
        state.updates.state().not_started.remove(id);
        state.machines.update_canceled(id);
    }
}

fn not_started(state: &MachinesState, id: &MachineId, message: &str) {
    let result = UpdateResult::failed(message);
    state.machines.forget_result(id);
    state
        .updates
        .state()
        .not_started
        .insert(id.clone(), result.clone());
    state
        .machines
        .publish("machine.update", update_data(id, &result));
    state.machines.tell_how_it_ended(id, &result);
}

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

async fn now(
    State(state): State<MachinesState>,
    auth: Option<Extension<Auth>>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    press(&state, auth, body, Button::Now).await
}

async fn cancel(
    State(state): State<MachinesState>,
    auth: Option<Extension<Auth>>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    press(&state, auth, body, Button::Cancel).await
}

async fn press(
    state: &MachinesState,
    auth: Option<Extension<Auth>>,
    body: Result<Bytes, BytesRejection>,
    button: Button,
) -> Response {
    if let Err(resp) = browser_sign_in(auth) {
        return resp;
    }
    let machine = match object(body).and_then(machine_field) {
        Ok(machine) => machine,
        Err(e) => return e.into_response(),
    };
    pressed(if machine == LOCAL {
        press_local(state, button)
    } else {
        press_remote(state, &machine, button).await
    })
}

fn machine_field(body: Map<String, Value>) -> Result<MachineId, ApiError> {
    string_field(&body, "machine").map(str::to_string)
}

pub(crate) fn press_local(state: &MachinesState, button: Button) -> Result<(), ApiError> {
    let result = state.self_update.press(button);
    result.map_err(|e| match e {
        self_update::NotPressed::NotWaiting => errors::not_waiting(),
        self_update::NotPressed::Held => errors::update_running(ALREADY_UPDATING),
    })
}

async fn press_remote(
    state: &MachinesState,
    id: &MachineId,
    button: Button,
) -> Result<(), ApiError> {
    let pressed = state.machines.press(id, button).await;
    pressed.map_err(|e| match e {
        NotPressed::NotFound => ApiError::machine_not_found(),
        NotPressed::Offline => ApiError::machine_offline(),
        NotPressed::NotWaiting => errors::not_waiting(),
        NotPressed::Updating(message) => errors::update_running(message),
        NotPressed::NoAnswer => errors::machine_unreachable(),
    })
}

pub(crate) fn pressed(result: Result<(), ApiError>) -> Response {
    match result {
        Ok(()) => (StatusCode::ACCEPTED, Json(json!({}))).into_response(),
        Err(e) => e.into_response(),
    }
}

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
    let is_older = !wanted.machines.is_empty() && {
        let latest = latest(&state).await;
        let is_newer = |a: &str, b: &str| state.self_update.updater().is_newer(a, b);
        local_has_update(state.base_hooks.version(), latest.as_deref(), &is_newer)
    };
    let local = wanted.local || is_older;
    if wanted
        .machines
        .iter()
        .any(|id| state.machines.is_followed(id))
    {
        return errors::update_running(ALREADY_UPDATING).into_response();
    }
    if is_older && !wanted.local && join_the_batch(&state, &wanted.machines) {
        return accepted(true, &wanted.machines);
    }
    let is_blocked = match state.self_update.current() {
        Some(update) if update.is_installing() => true,
        Some(update) if update.is_followed() => local,
        _ => local && state.machines.one_that_installs().is_some(),
    };
    if is_blocked {
        return errors::update_running(ALREADY_UPDATING).into_response();
    }
    let batch = Batch {
        id: ulid::Ulid::new().to_string(),
        local,
        machines: wanted.machines,
        started: !local,
    };
    if local {
        return start_local(&state, batch).await;
    }
    start_remotes(&state, &batch.machines);
    let answer = accepted(batch.local, &batch.machines);
    state.updates.state().batch = Some(batch);
    answer
}

fn accepted(local: bool, machines: &[MachineId]) -> Response {
    let answer = json!({ "local": local, "machines": machines });
    (StatusCode::ACCEPTED, Json(answer)).into_response()
}

fn join_the_batch(state: &MachinesState, machines: &[MachineId]) -> bool {
    let joined = state
        .self_update
        .before_it_installs(|| state.updates.join(machines));
    joined.is_some()
}

async fn start_local(state: &MachinesState, batch: Batch) -> Response {
    end_the_wait_of_the_batch(state).await;
    match state.self_update.begin(AskedBy::Web).await {
        Begin::Started => {
            let answer = accepted(true, &batch.machines);
            state.updates.wait_with(batch);
            answer
        }
        Begin::Running => errors::update_running(ALREADY_UPDATING).into_response(),
        Begin::Busy(message) => errors::update_running(message).into_response(),
        Begin::Other(message) => errors::update_start_failed(message).into_response(),
    }
}

const SETTLE_WITHIN: Duration = Duration::from_secs(300);
const SETTLE_POLL: Duration = Duration::from_millis(200);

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
    let result = state.self_update.ended().await;
    let go_on = matches!(
        result,
        Some(UpdateResult::Done { .. } | UpdateResult::UpToDate { .. })
    );
    if go_on {
        settle(state, &plan.machines).await;
    }
    let _gate = state.updates.gate.lock().await;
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
