//! Adding a machine (PRD-33 C9): probing it, then a job in the background that says how it goes
//! in `machine.add` events (`data.job` names it), in these steps:
//!
//! 1. `connect`: the host key the user checked (the probe) is pinned; when the hub's keys did
//!    not log in, a password puts the hub's key there, or the job stops at `needs_password` and
//!    the probe waits for the next try (its pin is taken out again).
//! 2. `system`: a supported system, not root, and whether a hub is there (its executable).
//! 3. `install`, only without a hub: the machine downloads the install script and the hub from
//!    the Release itself (ADR-33-5), so this hub never needs the other system's executable and
//!    the machine gets exactly what a user installing by hand would. A machine that cannot
//!    reach the Release fails here.
//! 4. `hub`: the first half of connecting (`Machines::open`) reads the remote `hubId`, which
//!    tells this hub itself (`SELF`) and a hub on the list already (`DUPLICATE`, whatever
//!    address it was reached by) apart.
//! 5. `connect_hub`: the row, then the forward becomes the machine's connection.
//!
//! A job that fails or is cancelled leaves nothing of the machine on this hub: no row, no host
//! key, no forward. On the machine it undoes only what it did itself: a hub it installed is
//! removed once the job got past the install (or was cancelled during it), with its data folder
//! only when the job made that too (a hub uninstalled without `--purge` left its data, which
//! the install picked up); a failed install keeps its log; a hub that was there before is never
//! touched. A redeploy keeps the machine on the list whatever happens.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use axum::Json;
use axum::Router;
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Extension, Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, post};
use hub_ssh::{Pinned, RemoteCmd, RemoteOs, Resolved, Secret, SshError, Target, parse_target};
use rusqlite::{OptionalExtension, params};
use serde_json::{Map, Value, json};
use tokio::sync::watch;

use super::api::probe_failed;
use super::probes::Probed;
use super::remote::RemoteKind;
use super::{MachineId, MachineRow, MachineState, OpenError, Opened, Reason};
use crate::auth::Auth;
use crate::body::{object, string_field};
use crate::error::ApiError;
use crate::lock::browser_sign_in;
use crate::server::AppState;

#[cfg(test)]
mod tests;

pub const PROBE_PATH: &str = "/api/machines/probe";
pub const JOB_PATH: &str = "/api/machines/jobs/{job}";
pub const REDEPLOY_PATH: &str = "/api/machines/{id}/redeploy";

/// The routes besides `POST /api/machines`, which shares its route with the list.
pub(crate) fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route(PROBE_PATH, post(probe))
        .route(JOB_PATH, delete(cancel))
        .route(REDEPLOY_PATH, post(redeploy))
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
        Err(e) => return probe_failed(&state, &format!("probe {shown}"), e).into_response(),
    };
    let probe = match ssh.probe(&target).await {
        Ok(probe) => probe,
        Err(e) => return probe_failed(&state, &format!("probe {shown}"), e).into_response(),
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

/// `user@host:port` after the ssh config: what tells two machines apart before their hub ids
/// are known.
pub(crate) fn resolved_key(r: &Resolved) -> String {
    format!("{}@{}:{}", r.user, r.host, r.port)
}

/// The target as `parse_target` reads it back: what a machine's row keeps.
pub(crate) fn target_text(t: &Target) -> String {
    let mut out = String::new();
    if let Some(user) = &t.user {
        out.push_str(user);
        out.push('@');
    }
    if t.host.contains(':') {
        out.push_str(&format!("[{}]", t.host));
    } else {
        out.push_str(&t.host);
    }
    if let Some(port) = t.port {
        out.push_str(&format!(":{port}"));
    }
    out
}

/// Whether Alweice Hub runs on that system: Linux on x86_64 or aarch64, Windows 11 24H2
/// (build 26100) or later on x64. Same list as the install scripts.
pub(crate) fn supported(os: &RemoteOs) -> bool {
    match os {
        RemoteOs::Linux { arch } => arch == "x86_64" || arch == "aarch64",
        RemoteOs::Windows { build, arch } => {
            *build >= hub_platform::MIN_WINDOWS_BUILD && arch == "AMD64"
        }
    }
}

fn kind_of(os: &RemoteOs) -> RemoteKind {
    match os {
        RemoteOs::Linux { .. } => RemoteKind::Linux,
        RemoteOs::Windows { .. } => RemoteKind::Windows,
    }
}

/// What a failed SSH call in a job ends it with. A failure to write the hub's own SSH files
/// (`Io`) shows as `UNREACHABLE` too; the log has the cause.
pub(crate) fn job_error(e: &SshError) -> ApiError {
    match e {
        SshError::AuthFailed => ApiError::auth_failed(),
        SshError::HostKeyChanged => ApiError::host_key_mismatch(),
        SshError::HostKeyUnknown => ApiError::host_key_unknown(),
        SshError::Timeout => ApiError::timeout(),
        SshError::SshMissing => ApiError::ssh_missing(),
        _ => ApiError::unreachable(),
    }
}

/// `detect_os` answers another system (macOS) or shell with `Remote`.
pub(crate) fn detect_error(e: &SshError) -> ApiError {
    match e {
        SshError::Remote { .. } => ApiError::unsupported_os(),
        e => job_error(e),
    }
}

/// Where machines download the install script from (`<base>/install.sh`, `<base>/install.ps1`):
/// the GitHub Pages site of the Release.
pub(crate) const INSTALL_BASE: &str = "https://always0537.github.io/alweice-hub";

/// How long the install may take on the machine, downloads included.
const INSTALL_TIMEOUT: Duration = Duration::from_secs(300);

/// How long removing a hub this job installed may take.
const PURGE_TIMEOUT: Duration = Duration::from_secs(60);

/// How much of the install's output a failure carries.
const INSTALL_LOG_MAX: usize = 4096;

/// The last `max` bytes of `text`, starting on a character boundary.
fn tail(text: &str, max: usize) -> &str {
    let mut start = text.len().saturating_sub(max);
    while !text.is_char_boundary(start) {
        start += 1;
    }
    &text[start..]
}

/// The remote log the install names in its output (`... Log: <path>`), the last one.
pub(crate) fn install_log_path(output: &str) -> Option<String> {
    output.lines().rev().find_map(|line| {
        let (_, path) = line.rsplit_once("Log: ")?;
        let path = path.trim();
        (!path.is_empty()).then(|| path.to_string())
    })
}

/// What an install that did not end well ends the job with: a nonzero exit or no end in time
/// is `INSTALL_FAILED` with the end of its output; losing the connection is that.
fn install_error(e: SshError) -> Stop {
    let output = match e {
        SshError::Remote {
            stdout_tail,
            stderr_tail,
            ..
        } => format!("{stdout_tail}{stderr_tail}"),
        SshError::Timeout => String::new(),
        e => return job_error(&e).into(),
    };
    Stop::Failed {
        error: ApiError::install_failed(install_log_path(&output).as_deref()),
        log: Some(tail(&output, INSTALL_LOG_MAX).to_string()),
    }
}

/// The jobs under way, by id.
#[derive(Default)]
pub(crate) struct Jobs {
    entries: Mutex<HashMap<String, Running>>,
}

struct Running {
    /// See [`resolved_key`] (a redeploy: the machine's id); one job per machine at a time.
    key: String,
    cancel: watch::Sender<bool>,
}

impl Jobs {
    fn entries(&self) -> MutexGuard<'_, HashMap<String, Running>> {
        self.entries.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// A new job for `key`: its id and what says it was cancelled; `None` while another job
    /// for `key` is under way.
    fn start(&self, key: String) -> Option<(String, watch::Receiver<bool>)> {
        let mut entries = self.entries();
        if entries.values().any(|r| r.key == key) {
            return None;
        }
        let id = ulid::Ulid::new().to_string();
        let (cancel, cancelled) = watch::channel(false);
        entries.insert(id.clone(), Running { key, cancel });
        Some((id, cancelled))
    }

    /// Asks the job to stop; `false` when no such job is under way.
    fn cancel(&self, id: &str) -> bool {
        match self.entries().get(id) {
            Some(running) => {
                running.cancel.send_replace(true);
                true
            }
            None => false,
        }
    }

    fn finish(&self, id: &str) {
        self.entries().remove(id);
    }
}

/// The body of `POST /api/machines`.
struct AddBody {
    probe: String,
    name: String,
    password: Option<Secret>,
}

fn add_body(body: Result<Bytes, BytesRejection>) -> Result<AddBody, ApiError> {
    let mut body: Map<String, Value> = object(body)?;
    let probe = string_field(&body, "probe")?.to_string();
    let raw = body
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(ApiError::invalid_name)?;
    let name = super::api::machine_name(raw)?;
    let password = match body.remove("password") {
        None => None,
        Some(Value::String(password)) if !password.is_empty() => Some(Secret::new(password)),
        Some(_) => {
            return Err(ApiError::bad_request(
                "\"password\" must be a non-empty string.",
            ));
        }
    };
    Ok(AddBody {
        probe,
        name,
        password,
    })
}

/// `POST /api/machines` with `{"probe", "name", "password"?}`: `202 {"job"}`, then the job adds
/// the machine in the background and says how it goes in `machine.add` events.
pub(crate) async fn add(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if let Err(resp) = browser_sign_in(auth) {
        return resp;
    }
    let body = match add_body(body) {
        Ok(body) => body,
        Err(e) => return e.into_response(),
    };
    let Some(probed) = state.probes.take(&body.probe) else {
        return ApiError::probe_expired().into_response();
    };
    let Some(key) = probed
        .resolved
        .as_ref()
        .filter(|_| probed.machine.is_none())
        .map(resolved_key)
    else {
        // A host key check of a machine on the list: still good for that.
        state.probes.put_back(body.probe, probed);
        return ApiError::probe_expired().into_response();
    };
    let Some((id, cancelled)) = state.add_jobs.start(key.clone()) else {
        state.probes.put_back(body.probe, probed);
        return ApiError::duplicate_job().into_response();
    };
    let job = Job::new(id.clone(), state, cancelled);
    let add = Add {
        probe_id: body.probe,
        probed,
        name: body.name,
        key,
    };
    tokio::spawn(job.add(add, body.password));
    (StatusCode::ACCEPTED, Json(json!({ "job": id }))).into_response()
}

/// `DELETE /api/machines/jobs/{job}`: `204`, and the job stops as soon as it can, undoes what
/// it did and ends `failed` `CANCELLED`.
async fn cancel(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    Path(job): Path<String>,
) -> Response {
    if let Err(resp) = browser_sign_in(auth) {
        return resp;
    }
    if state.add_jobs.cancel(&job) {
        StatusCode::NO_CONTENT.into_response()
    } else {
        ApiError::not_found().into_response()
    }
}

/// `POST /api/machines/{id}/redeploy`: `202 {"job"}`, then a job installs the hub on the
/// machine again when it is not there and connects it.
async fn redeploy(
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
    if let Some(resp) = super::api::updating(&state, &id) {
        return resp;
    }
    let Some((job_id, cancelled)) = state.add_jobs.start(format!("machine {id}")) else {
        return ApiError::duplicate_job().into_response();
    };
    let job = Job::new(job_id.clone(), state, cancelled);
    tokio::spawn(job.redeploy(row));
    (StatusCode::ACCEPTED, Json(json!({ "job": job_id }))).into_response()
}

/// What adding a machine starts from.
struct Add {
    probe_id: String,
    probed: Probed,
    name: String,
    /// See [`resolved_key`]: the machine's `dedupe_key` when its hub reports no id.
    key: String,
}

/// How a job ended other than done.
enum Stop {
    /// The keys did not log in and there was no password; the probe is still good.
    NeedsPassword,
    Failed {
        error: ApiError,
        /// The output of a failed install.
        log: Option<String>,
    },
}

impl From<ApiError> for Stop {
    fn from(error: ApiError) -> Stop {
        Stop::Failed { error, log: None }
    }
}

impl Stop {
    fn cancelled() -> Stop {
        ApiError::cancelled().into()
    }

    fn is_cancelled(&self) -> bool {
        matches!(self, Stop::Failed { error, .. } if error.code == ApiError::cancelled().code)
    }
}

/// The steps, in order; what `machine.add` says the job is at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Step {
    Connect,
    System,
    Install,
    Hub,
    ConnectHub,
}

impl Step {
    fn name(self) -> &'static str {
        match self {
            Step::Connect => "connect",
            Step::System => "system",
            Step::Install => "install",
            Step::Hub => "hub",
            Step::ConnectHub => "connect_hub",
        }
    }
}

/// What the `system` step found.
struct System {
    kind: RemoteKind,
    has_hub: bool,
    /// The data folder is there, with or without a hub (one uninstalled without `--purge`).
    has_data: bool,
}

/// How a hub this job installed is removed again: with its data folder only when this job
/// made that folder too. One that was there kept its data through an uninstall; the user's
/// sessions and settings are in it.
fn removal(kind: RemoteKind, had_data: bool) -> RemoteCmd {
    if had_data {
        kind.uninstall()
    } else {
        kind.purge()
    }
}

/// `machines.os` of a remote kind.
fn os_name(kind: RemoteKind) -> &'static str {
    match kind {
        RemoteKind::Linux => "linux",
        RemoteKind::Windows => "windows",
    }
}

/// What a job ends with when its machine could not be connected for `reason`.
fn reason_error(reason: Reason) -> ApiError {
    match reason {
        Reason::Timeout => ApiError::timeout(),
        Reason::AuthFailed => ApiError::auth_failed(),
        Reason::HostKeyChanged => ApiError::host_key_mismatch(),
        Reason::HostKeyUnknown => ApiError::host_key_unknown(),
        Reason::SshMissing => ApiError::ssh_missing(),
        Reason::Unofficial => ApiError::unofficial_hub(),
        Reason::Unreachable | Reason::HubMissing | Reason::StartFailed | Reason::Disconnected => {
            ApiError::unreachable()
        }
    }
}

/// What the `hub` step ends with when the remote core could not be reached through a forward.
fn open_error(e: OpenError) -> ApiError {
    match e {
        OpenError::Offline { reason, .. } | OpenError::NotChecked { reason, .. } => {
            reason_error(reason)
        }
        OpenError::Unofficial { .. } => ApiError::unofficial_hub(),
        OpenError::Abandoned => ApiError::unreachable(),
    }
}

/// Whether the hub being added is this one: the user typed this machine's own address.
pub(crate) fn is_self(remote: Option<&str>, local: Option<&str>) -> bool {
    remote.is_some() && remote == local
}

/// The `dedupe_key` of a machine: its hub's id, or, from a hub too old to report one, where its
/// ssh login goes.
pub(crate) fn dedupe_key(remote_hub_id: Option<&str>, resolved_key: &str) -> String {
    remote_hub_id.unwrap_or(resolved_key).to_string()
}

/// Whether a hub this job installed is removed when the job ends without the machine: when it
/// was cancelled once the install began, and when adding failed after the install. A failed
/// install itself keeps what it left (its log is there); a redeploy that fails later keeps
/// the hub too (the machine stays on the list).
fn purges(fresh: bool, step: Step, cancelled: bool, adding: bool) -> bool {
    fresh && (cancelled || (adding && step >= Step::Hub))
}

/// The name of the machine on the list with this `dedupe_key`.
async fn listed_as(state: &AppState, key: &str) -> Result<Option<String>, ApiError> {
    let key = key.to_string();
    state
        .db
        .call(move |c| {
            c.query_row(
                "SELECT name FROM machines WHERE dedupe_key = ?1",
                [key],
                |r| r.get(0),
            )
            .optional()
        })
        .await
        .map_err(|e| state.internal("look for a machine's hub", e))
}

/// How long ending a cancelled install may take, and then waiting for its ssh to say so.
const STOP_INSTALL_TIMEOUT: Duration = Duration::from_secs(30);

/// How long a redeployed machine may take to connect.
const REDEPLOY_CONNECT_WITHIN: Duration = Duration::from_secs(90);

/// Returns once the job is cancelled; never when the cancel can no longer come.
async fn until_cancelled(cancelled: &mut watch::Receiver<bool>) {
    if cancelled.wait_for(|c| *c).await.is_err() {
        std::future::pending::<()>().await;
    }
}

/// One job: its progress, which the clean-up after a failure reads.
struct Job {
    id: String,
    state: Arc<AppState>,
    cancelled: watch::Receiver<bool>,
    step: Step,
    /// The machine this job logs in to: pinned by this job when adding one.
    pinned: Option<Pinned>,
    kind: Option<RemoteKind>,
    /// No hub was there before this job installed one.
    fresh: bool,
    /// The data folder was there before this job installed a hub.
    had_data: bool,
    /// The forward the `hub` step opened, until it becomes the machine's connection. In a
    /// mutex only so that the job is `Sync` (the forward is `Send` only) and its future `Send`.
    opened: Mutex<Option<Opened>>,
    /// The program found there, when it is not official: the machine is added offline, for the
    /// user to decide (PRD-59).
    held: Option<String>,
    /// The machine this job put on the list, until the job is done.
    added: Option<MachineId>,
}

impl Job {
    fn new(id: String, state: Arc<AppState>, cancelled: watch::Receiver<bool>) -> Job {
        Job {
            id,
            state,
            cancelled,
            step: Step::Connect,
            pinned: None,
            kind: None,
            fresh: false,
            had_data: false,
            opened: Mutex::new(None),
            held: None,
            added: None,
        }
    }

    fn take_opened(&mut self) -> Option<Opened> {
        self.opened
            .get_mut()
            .unwrap_or_else(|p| p.into_inner())
            .take()
    }

    fn publish(&self, data: Value) {
        self.state.sessions.publish("machine.add", None, data);
    }

    fn is_cancelled(&self) -> bool {
        *self.cancelled.borrow()
    }

    /// Starts `step` and says so, unless the job was cancelled.
    fn step(&mut self, step: Step) -> Result<(), Stop> {
        if self.is_cancelled() {
            return Err(Stop::cancelled());
        }
        self.step = step;
        self.publish(json!({ "job": self.id, "step": step.name(), "status": "running" }));
        Ok(())
    }

    /// `work`, unless the job is cancelled first; then `work` is dropped, which ends the ssh it
    /// runs.
    async fn or_cancel<T>(&self, work: impl Future<Output = T>) -> Result<T, Stop> {
        let mut cancelled = self.cancelled.clone();
        tokio::select! {
            biased;
            () = until_cancelled(&mut cancelled) => Err(Stop::cancelled()),
            done = work => Ok(done),
        }
    }

    /// Runs `ssh` on the machine, logging in with keys.
    async fn exec(&self, p: &Pinned, cmd: &RemoteCmd) -> Result<hub_ssh::Output, SshError> {
        self.state
            .machines
            .ssh()
            .exec(p, cmd, hub_ssh::DEFAULT_TIMEOUT)
            .await
    }

    fn log_failure(&self, what: &str, e: &dyn std::fmt::Display) {
        self.state
            .log
            .info(&format!("Machine job {}: {what}: {e}", self.id));
    }

    async fn add(mut self, add: Add, password: Option<Secret>) {
        let outcome = self.add_steps(&add, password).await;
        match outcome {
            Ok(machine) => {
                self.state.add_jobs.finish(&self.id);
                self.publish(json!({ "job": self.id, "status": "done", "machine": machine }));
            }
            Err(Stop::NeedsPassword) => {
                // The next try pins the probe again.
                self.forget_host_key().await;
                self.state.probes.put_back(add.probe_id, add.probed);
                self.state.add_jobs.finish(&self.id);
                self.publish(json!({ "job": self.id, "status": "needs_password" }));
            }
            Err(stop) => {
                self.clean_up(stop.is_cancelled(), true).await;
                self.forget_host_key().await;
                self.state.add_jobs.finish(&self.id);
                self.publish_failed(stop);
            }
        }
    }

    async fn redeploy(mut self, row: MachineRow) {
        let outcome = self.redeploy_steps(&row).await;
        match outcome {
            Ok(()) => {
                self.state.add_jobs.finish(&self.id);
                self.publish(json!({ "job": self.id, "status": "done", "machine": row.id }));
            }
            Err(stop) => {
                // The machine stays on the list as it is, its host key too.
                self.clean_up(stop.is_cancelled(), false).await;
                self.state.add_jobs.finish(&self.id);
                self.publish_failed(stop);
            }
        }
    }

    fn publish_failed(&self, stop: Stop) {
        let Stop::Failed { error, log } = stop else {
            return;
        };
        let mut failure = json!({ "code": error.code, "message": error.message });
        if let Some(log) = log {
            failure["log"] = Value::String(log);
        }
        self.publish(json!({ "job": self.id, "status": "failed", "error": failure }));
    }

    async fn add_steps(&mut self, add: &Add, password: Option<Secret>) -> Result<MachineId, Stop> {
        self.step(Step::Connect)?;
        let ssh = self.state.machines.ssh().clone();
        let pinned = ssh.pin(&add.probed.probe).await.map_err(|e| {
            self.log_failure("pinning the host key", &e);
            job_error(&e)
        })?;
        self.pinned = Some(pinned.clone());
        let mut os = None;
        if !add.probed.probe.key_works {
            let password = password.ok_or(Stop::NeedsPassword)?;
            let found = self
                .or_cancel(ssh.detect_os_with_password(&pinned, &password))
                .await?
                .map_err(|e| {
                    self.log_failure("finding the system", &e);
                    detect_error(&e)
                })?;
            // Nothing is left on a machine the hub cannot run on.
            if !supported(&found) {
                return Err(ApiError::unsupported_os().into());
            }
            self.or_cancel(ssh.install_key(&pinned, password, &found))
                .await?
                .map_err(|e| {
                    self.log_failure("putting the hub's key there", &e);
                    job_error(&e)
                })?;
            os = Some(found);
        }
        let system = self.system(&pinned, os).await?;
        self.install(&pinned, &system).await?;
        let hub_id = self.hub(&pinned, system.kind).await?;
        let key = dedupe_key(hub_id.as_deref(), &add.key);
        if let Some(name) = listed_as(&self.state, &key).await? {
            return Err(ApiError::duplicate(&name).into());
        }
        self.connect_hub(add, &pinned, system.kind, hub_id, key)
            .await
    }

    /// A redeploy: the steps of adding with the machine's own host key and row, and the
    /// machine connected as usual in the end.
    async fn redeploy_steps(&mut self, row: &MachineRow) -> Result<(), Stop> {
        self.step(Step::Connect)?;
        let target = parse_target(&row.target).map_err(|e| {
            self.log_failure("reading the target", &e);
            ApiError::unreachable()
        })?;
        let pinned = Pinned {
            target,
            alias: row.host_key_alias.clone(),
        };
        self.pinned = Some(pinned.clone());
        let system = self.system(&pinned, None).await?;
        self.install(&pinned, &system).await?;
        self.step(Step::ConnectHub)?;
        self.connect_again(&row.id).await
    }

    /// Connects the machine on the list (or waits for the attempt under way) and says how it
    /// went. A cancel takes the machine offline.
    async fn connect_again(&self, id: &MachineId) -> Result<(), Stop> {
        let machines = self.state.machines.clone();
        let connected = async {
            machines.connect(id).await;
            let deadline = tokio::time::Instant::now() + REDEPLOY_CONNECT_WITHIN;
            loop {
                match machines.get(id) {
                    Some(view) if view.state == MachineState::Connecting => {}
                    view => return view,
                }
                if tokio::time::Instant::now() >= deadline {
                    return machines.get(id);
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        };
        let view = match self.or_cancel(connected).await {
            Ok(view) => view,
            Err(stop) => {
                // Gives up whatever attempt to connect is under way.
                self.state
                    .machines
                    .disconnect(id, Reason::Disconnected)
                    .await;
                return Err(stop);
            }
        };
        match view {
            Some(view) if view.state == MachineState::Connected => Ok(()),
            Some(view) => Err(reason_error(view.reason.unwrap_or(Reason::Unreachable)).into()),
            None => Err(ApiError::machine_not_found().into()),
        }
    }

    /// The `system` step: what runs there, not as root, and whether a hub is there already
    /// (its executable, whether it runs or not).
    async fn system(&mut self, p: &Pinned, os: Option<RemoteOs>) -> Result<System, Stop> {
        self.step(Step::System)?;
        let ssh = self.state.machines.ssh().clone();
        let os = match os {
            Some(os) => os,
            None => self.or_cancel(ssh.detect_os(p)).await?.map_err(|e| {
                self.log_failure("finding the system", &e);
                detect_error(&e)
            })?,
        };
        if !supported(&os) {
            return Err(ApiError::unsupported_os().into());
        }
        let kind = kind_of(&os);
        self.kind = Some(kind);
        if kind == RemoteKind::Linux {
            let uid = self
                .or_cancel(self.exec(p, &RemoteCmd::sh("id -u")))
                .await?
                .map_err(|e| {
                    self.log_failure("reading the user id", &e);
                    job_error(&e)
                })?;
            if uid.stdout.trim() == "0" {
                return Err(ApiError::root_user().into());
            }
        }
        let has_hub = self
            .test(p, kind, &kind.has_hub(), "looking for a hub")
            .await?;
        let has_data = has_hub
            || self
                .test(p, kind, &kind.has_data(), "looking for a data folder")
                .await?;
        Ok(System {
            kind,
            has_hub,
            has_data,
        })
    }

    /// The answer of a yes-or-no command ([`RemoteKind::has_hub`] and the like).
    async fn test(
        &self,
        p: &Pinned,
        kind: RemoteKind,
        cmd: &RemoteCmd,
        what: &str,
    ) -> Result<bool, Stop> {
        match (kind, self.or_cancel(self.exec(p, cmd)).await?) {
            (RemoteKind::Linux, Ok(_)) => Ok(true),
            (RemoteKind::Linux, Err(SshError::Remote { code: 1, .. })) => Ok(false),
            (RemoteKind::Windows, Ok(out)) => Ok(out.stdout.trim() == "True"),
            (_, Err(e)) => {
                self.log_failure(what, &e);
                Err(job_error(&e).into())
            }
        }
    }

    /// The `install` step, unless a hub is there: the machine downloads the install script and
    /// the hub from the Release itself (ADR-33-5). A cancel ends the install on the machine
    /// (dropping ssh would not: the remote shell does not notice) and waits until it has.
    async fn install(&mut self, p: &Pinned, system: &System) -> Result<(), Stop> {
        if system.has_hub {
            return Ok(());
        }
        self.step(Step::Install)?;
        self.fresh = true;
        self.had_data = system.has_data;
        let base = self.state.config.hooks.install_base().to_string();
        let cmd = system.kind.install(&base).map_err(|e| {
            self.log_failure(&format!("the install address {base}"), &e);
            ApiError::install_failed(None)
        })?;
        let ssh = self.state.machines.ssh().clone();
        let install = ssh.exec(p, &cmd, INSTALL_TIMEOUT);
        tokio::pin!(install);
        let mut cancelled = self.cancelled.clone();
        let result = tokio::select! {
            result = &mut install => result,
            () = until_cancelled(&mut cancelled) => {
                let stop = ssh.exec(p, &system.kind.stop_install(), STOP_INSTALL_TIMEOUT).await;
                if let Err(e) = stop {
                    self.log_failure("ending the install", &e);
                }
                if tokio::time::timeout(STOP_INSTALL_TIMEOUT, &mut install).await.is_err() {
                    self.log_failure("ending the install", &"it did not end in time");
                }
                return Err(Stop::cancelled());
            }
        };
        if let Err(e) = result {
            self.log_failure("installing", &e);
            if e == SshError::Timeout {
                // Still running there, in its own process group: ssh ending did not end it.
                let stop = system.kind.stop_install();
                if let Err(e) = ssh.exec(p, &stop, STOP_INSTALL_TIMEOUT).await {
                    self.log_failure("ending the install", &e);
                }
            }
            return Err(install_error(e));
        }
        Ok(())
    }

    /// The `hub` step: the remote core runs and answers through a forward of this job; its
    /// `hubId` (`None` from a hub too old to report one). Refuses this hub itself.
    async fn hub(&mut self, p: &Pinned, kind: RemoteKind) -> Result<Option<String>, Stop> {
        self.step(Step::Hub)?;
        let machines = self.state.machines.clone();
        let hub_id = match self.or_cancel(machines.open(p, os_name(kind))).await? {
            Ok(opened) => {
                let hub_id = opened.hub_id.clone();
                *self.opened.get_mut().unwrap_or_else(|p| p.into_inner()) = Some(opened);
                hub_id
            }
            Err(OpenError::Unofficial {
                build,
                hub_id,
                detail,
            }) => {
                self.log_failure("checking the remote hub", &detail);
                self.held = Some(build);
                hub_id
            }
            Err(e) => {
                if let OpenError::Offline { detail, .. } | OpenError::NotChecked { detail, .. } = &e
                {
                    self.log_failure("reaching the remote hub", detail);
                }
                return Err(open_error(e).into());
            }
        };
        let hub_id = match self.state.config.hooks.add_hub_id() {
            Some(id) => Some(id.to_string()),
            None => hub_id,
        };
        if let Some(hold) = self.state.config.hooks.add_hold()
            && let Ok(permit) = self.or_cancel(hold.acquire()).await?
        {
            permit.forget();
        }
        let local = self
            .state
            .db
            .call(|c| crate::store::hub_id(c))
            .await
            .map_err(|e| self.state.internal("read this hub's id", e))?;
        if is_self(hub_id.as_deref(), local.as_deref()) {
            return Err(ApiError::self_hub().into());
        }
        Ok(hub_id)
    }

    /// The `connect_hub` step: the machine's row, then the forward becomes its connection
    /// (or, with a program that is not official, the machine stays offline).
    async fn connect_hub(
        &mut self,
        add: &Add,
        p: &Pinned,
        kind: RemoteKind,
        hub_id: Option<String>,
        key: String,
    ) -> Result<MachineId, Stop> {
        self.step(Step::ConnectHub)?;
        let row = MachineRow {
            id: ulid::Ulid::new().to_string(),
            name: add.name.clone(),
            target: target_text(&add.probed.target),
            host_key_alias: p.alias.clone(),
            remote_hub_id: hub_id,
            dedupe_key: key,
            os: os_name(kind).to_string(),
            created_at: self.state.config.clock.now(),
            trusted_build: None,
        };
        let stored = row.clone();
        let written = self
            .state
            .db
            .call(move |c| {
                c.execute(
                    "INSERT INTO machines (id, name, target, host_key_alias, remote_hub_id,
                                           dedupe_key, os, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![
                        stored.id,
                        stored.name,
                        stored.target,
                        stored.host_key_alias,
                        stored.remote_hub_id,
                        stored.dedupe_key,
                        stored.os,
                        stored.created_at
                    ],
                )
            })
            .await;
        if let Err(e) = written {
            // Most likely another job added the same hub meanwhile (dedupe_key is UNIQUE).
            return Err(match listed_as(&self.state, &row.dedupe_key).await? {
                Some(name) => ApiError::duplicate(&name),
                None => self.state.internal("store a machine", e),
            }
            .into());
        }
        self.added = Some(row.id.clone());
        let (opened, held) = (self.take_opened(), self.held.take());
        let machines = &self.state.machines;
        machines.insert(row.clone());
        match (opened, held) {
            (Some(opened), _) => machines.attach(&row.id, opened).await,
            (None, Some(build)) => machines.hold(&row.id, build).await,
            (None, None) => {
                return Err(self.state.internal("add a machine", "no forward").into());
            }
        }
        // Cancelled meanwhile: nobody has heard of the machine yet; the clean-up takes it off.
        if self.is_cancelled() {
            return Err(Stop::cancelled());
        }
        self.added = None;
        self.state.sessions.publish(
            "machine.added",
            None,
            json!({ "id": row.id, "name": row.name }),
        );
        Ok(row.id)
    }

    /// Undoes what this job did before it failed or was cancelled: the forward it opened, the
    /// machine it put on the list, and (see [`purges`]) the hub it installed. A hub that was
    /// there before is never touched.
    async fn clean_up(&mut self, cancelled: bool, adding: bool) {
        if let Some(opened) = self.take_opened() {
            opened.close().await;
        }
        if let Some(id) = self.added.take() {
            let machines = &self.state.machines;
            machines.disconnect(&id, Reason::Disconnected).await;
            let row_id = id.clone();
            let deleted = self
                .state
                .db
                .call(move |c| c.execute("DELETE FROM machines WHERE id = ?1", [row_id]))
                .await;
            if let Err(e) = deleted {
                self.log_failure("taking the machine off the list", &e);
            }
            machines.remove(&id);
        }
        if !purges(self.fresh, self.step, cancelled, adding) {
            return;
        }
        let (Some(p), Some(kind)) = (self.pinned.clone(), self.kind) else {
            return;
        };
        let ssh = self.state.machines.ssh().clone();
        if let Err(e) = ssh
            .exec(&p, &removal(kind, self.had_data), PURGE_TIMEOUT)
            .await
        {
            self.log_failure("removing the hub it installed", &e);
        }
    }

    /// Takes this job's host key out of the hub's `known_hosts`: nothing is left of a machine
    /// that was not added.
    async fn forget_host_key(&self) {
        let Some(p) = &self.pinned else {
            return;
        };
        if let Err(e) = self.state.machines.ssh().forget_host_key(&p.alias).await {
            self.log_failure("forgetting the host key", &e);
        }
    }
}
