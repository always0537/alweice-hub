//! Adding a machine (PRD-33 C9).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use axum::Json;
use axum::Router;
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Extension, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use hub_ssh::{Pinned, RemoteCmd, RemoteOs, Resolved, Secret, SshError, Target, parse_target};
use rusqlite::{OptionalExtension, params};
use serde_json::{Map, Value, json};
use tokio::sync::watch;

use super::probes::Probed;
use super::remote::RemoteKind;
use super::{MachineId, MachineRow, OpenError, Opened, Reason};
use crate::auth::Auth;
use crate::body::{object, string_field};
use crate::error::ApiError;
use crate::lock::browser_sign_in;
use crate::server::AppState;

#[cfg(test)]
mod tests;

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
        RemoteOs::Windows { build, arch } => *build >= 26100 && arch == "AMD64",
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
    /// See [`resolved_key`]; one job per machine at a time.
    key: String,
    // Cancelling comes with its route.
    #[allow(dead_code)]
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
    let Some(resolved) = probed
        .resolved
        .as_ref()
        .filter(|_| probed.machine.is_none())
    else {
        // A host key check of a machine on the list: still good for that.
        state.probes.put_back(body.probe, probed);
        return ApiError::probe_expired().into_response();
    };
    let Some((id, cancelled)) = state.add_jobs.start(resolved_key(resolved)) else {
        state.probes.put_back(body.probe, probed);
        return ApiError::duplicate_job().into_response();
    };
    let key = resolved_key(resolved);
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
}

/// `machines.os` of a remote kind.
fn os_name(kind: RemoteKind) -> &'static str {
    match kind {
        RemoteKind::Linux => "linux",
        RemoteKind::Windows => "windows",
    }
}

/// What the `hub` step ends with when the remote core could not be reached through a forward.
fn open_error(e: OpenError) -> ApiError {
    match e {
        OpenError::Offline { reason, .. } => match reason {
            Reason::Timeout => ApiError::timeout(),
            Reason::AuthFailed => ApiError::auth_failed(),
            Reason::HostKeyChanged => ApiError::host_key_mismatch(),
            Reason::HostKeyUnknown => ApiError::host_key_unknown(),
            Reason::SshMissing => ApiError::ssh_missing(),
            Reason::Unreachable
            | Reason::HubMissing
            | Reason::StartFailed
            | Reason::Disconnected => ApiError::unreachable(),
        },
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

/// One job: its progress, which the clean-up after a failure reads.
struct Job {
    id: String,
    state: Arc<AppState>,
    #[allow(dead_code)]
    cancelled: watch::Receiver<bool>,
    step: Step,
    /// The host key pinned by this job (adding a machine).
    pinned: Option<Pinned>,
    kind: Option<RemoteKind>,
    /// No hub was there before this job installed one.
    fresh: bool,
    /// The forward the `hub` step opened, until it becomes the machine's connection. In a
    /// mutex only so that the job is `Sync` (the forward is `Send` only) and its future `Send`.
    opened: Mutex<Option<Opened>>,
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
            opened: Mutex::new(None),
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

    fn step(&mut self, step: Step) {
        self.step = step;
        self.publish(json!({ "job": self.id, "step": step.name(), "status": "running" }));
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
            .info(&format!("Adding a machine (job {}): {what}: {e}", self.id));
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
            Err(Stop::Failed { error, log }) => {
                self.clean_up().await;
                self.forget_host_key().await;
                self.state.add_jobs.finish(&self.id);
                self.publish_failed(&error, log);
            }
        }
    }

    fn publish_failed(&self, error: &ApiError, log: Option<String>) {
        let mut failure = json!({ "code": error.code, "message": error.message });
        if let Some(log) = log {
            failure["log"] = Value::String(log);
        }
        self.publish(json!({ "job": self.id, "status": "failed", "error": failure }));
    }

    async fn add_steps(&mut self, add: &Add, password: Option<Secret>) -> Result<MachineId, Stop> {
        self.step(Step::Connect);
        let ssh = self.state.machines.ssh().clone();
        let pinned = ssh.pin(&add.probed.probe).await.map_err(|e| {
            self.log_failure("pinning the host key", &e);
            job_error(&e)
        })?;
        self.pinned = Some(pinned.clone());
        let mut os = None;
        if !add.probed.probe.key_works {
            let password = password.ok_or(Stop::NeedsPassword)?;
            let found = ssh
                .detect_os_with_password(&pinned, &password)
                .await
                .map_err(|e| {
                    self.log_failure("finding the system", &e);
                    detect_error(&e)
                })?;
            // Nothing is left on a machine the hub cannot run on.
            if !supported(&found) {
                return Err(ApiError::unsupported_os().into());
            }
            ssh.install_key(&pinned, password, &found)
                .await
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

    /// The `system` step: what runs there, not as root, and whether a hub is there already
    /// (its executable, whether it runs or not).
    async fn system(&mut self, p: &Pinned, os: Option<RemoteOs>) -> Result<System, Stop> {
        self.step(Step::System);
        let os = match os {
            Some(os) => os,
            None => self.state.machines.ssh().detect_os(p).await.map_err(|e| {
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
            let uid = self.exec(p, &RemoteCmd::sh("id -u")).await.map_err(|e| {
                self.log_failure("reading the user id", &e);
                job_error(&e)
            })?;
            if uid.stdout.trim() == "0" {
                return Err(ApiError::root_user().into());
            }
        }
        let has_hub = match (kind, self.exec(p, &kind.has_hub()).await) {
            (RemoteKind::Linux, Ok(_)) => true,
            (RemoteKind::Linux, Err(SshError::Remote { code: 1, .. })) => false,
            (RemoteKind::Windows, Ok(out)) => out.stdout.trim() == "True",
            (_, Err(e)) => {
                self.log_failure("looking for a hub", &e);
                return Err(job_error(&e).into());
            }
        };
        Ok(System { kind, has_hub })
    }

    /// The `install` step, unless a hub is there: the machine downloads the install script and
    /// the hub from the Release itself (ADR-33-5).
    async fn install(&mut self, p: &Pinned, system: &System) -> Result<(), Stop> {
        if system.has_hub {
            return Ok(());
        }
        self.step(Step::Install);
        self.fresh = true;
        let base = self.state.config.hooks.install_base().to_string();
        let cmd = system.kind.install(&base).map_err(|e| {
            self.log_failure(&format!("the install address {base}"), &e);
            ApiError::install_failed(None)
        })?;
        let ssh = self.state.machines.ssh().clone();
        match ssh.exec(p, &cmd, INSTALL_TIMEOUT).await {
            Ok(_) => Ok(()),
            Err(e) => {
                self.log_failure("installing", &e);
                Err(install_error(e))
            }
        }
    }

    /// The `hub` step: the remote core runs and answers through a forward of this job; its
    /// `hubId` (`None` from a hub too old to report one). Refuses this hub itself.
    async fn hub(&mut self, p: &Pinned, kind: RemoteKind) -> Result<Option<String>, Stop> {
        self.step(Step::Hub);
        let opened = self
            .state
            .machines
            .open(p, os_name(kind))
            .await
            .map_err(|e| {
                if let OpenError::Offline { detail, .. } = &e {
                    self.log_failure("reaching the remote hub", detail);
                }
                open_error(e)
            })?;
        let hub_id = match self.state.config.hooks.add_hub_id() {
            Some(id) => Some(id.to_string()),
            None => opened.hub_id.clone(),
        };
        *self.opened.get_mut().unwrap_or_else(|p| p.into_inner()) = Some(opened);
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

    /// The `connect_hub` step: the machine's row, then the forward becomes its connection.
    async fn connect_hub(
        &mut self,
        add: &Add,
        p: &Pinned,
        kind: RemoteKind,
        hub_id: Option<String>,
        key: String,
    ) -> Result<MachineId, Stop> {
        self.step(Step::ConnectHub);
        let row = MachineRow {
            id: ulid::Ulid::new().to_string(),
            name: add.name.clone(),
            target: target_text(&add.probed.target),
            host_key_alias: p.alias.clone(),
            remote_hub_id: hub_id,
            dedupe_key: key,
            os: os_name(kind).to_string(),
            created_at: self.state.config.clock.now(),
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
        let Some(opened) = self.take_opened() else {
            return Err(self.state.internal("add a machine", "no forward").into());
        };
        let machines = &self.state.machines;
        machines.insert(row.clone());
        machines.attach(&row.id, opened).await;
        self.state.sessions.publish(
            "machine.added",
            None,
            json!({ "id": row.id, "name": row.name }),
        );
        Ok(row.id)
    }

    /// Undoes what this job did on the machine before it failed: the forward it opened goes,
    /// and a hub it installed is purged once the job got past the install (a failed install
    /// keeps its log there). A hub that was there before is never touched.
    async fn clean_up(&mut self) {
        if let Some(opened) = self.take_opened() {
            opened.close().await;
        }
        if !(self.fresh && self.step >= Step::Hub) {
            return;
        }
        let (Some(p), Some(kind)) = (self.pinned.clone(), self.kind) else {
            return;
        };
        let ssh = self.state.machines.ssh().clone();
        if let Err(e) = ssh.exec(&p, &kind.purge(), PURGE_TIMEOUT).await {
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
