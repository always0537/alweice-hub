use std::collections::HashMap;
use std::future::Future;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use axum::Json;
use axum::Router;
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Extension, Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, post};
use hub_base::auth::Auth;
use hub_base::body::{object, string_field};
use hub_base::error::ApiError;
use hub_base::lock::browser_sign_in;
use hub_ssh::{Pinned, RemoteCmd, RemoteOs, Resolved, Secret, SshError, Target, parse_target};
use rusqlite::{OptionalExtension, params};
use serde_json::{Map, Value, json};
use tokio::sync::watch;

use super::api::probe_failed;
use super::probes::Probed;
use super::remote::RemoteKind;
use super::{MachineId, MachineRow, MachineState, OpenError, Opened, Reason};
use crate::MachinesState;
use crate::errors;

#[cfg(test)]
mod tests;

pub const PROBE_PATH: &str = "/api/machines/probe";
pub const JOB_PATH: &str = "/api/machines/jobs/{job}";
pub const REDEPLOY_PATH: &str = "/api/machines/{id}/redeploy";

pub(crate) fn routes() -> Router<MachinesState> {
    Router::new()
        .route(PROBE_PATH, post(probe))
        .route(JOB_PATH, delete(cancel))
        .route(REDEPLOY_PATH, post(redeploy))
}

async fn probe(
    State(state): State<MachinesState>,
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
        return errors::invalid_target().into_response();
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

pub(crate) fn resolved_key(r: &Resolved) -> String {
    format!("{}@{}:{}", r.user, r.host, r.port)
}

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

/// The same list as in the install scripts.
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

pub(crate) fn job_error(e: &SshError) -> ApiError {
    match e {
        SshError::AuthFailed => errors::auth_failed(),
        SshError::HostKeyChanged => errors::host_key_mismatch(),
        SshError::HostKeyUnknown => errors::host_key_unknown(),
        SshError::Timeout => errors::timeout(),
        SshError::SshMissing => errors::ssh_missing(),
        _ => errors::unreachable(),
    }
}

pub(crate) fn detect_error(e: &SshError) -> ApiError {
    match e {
        SshError::Remote { .. } => errors::unsupported_os(),
        e => job_error(e),
    }
}

pub(crate) const INSTALL_BASE: &str = "https://always0537.github.io/alweice-hub";

const INSTALL_TIMEOUT: Duration = Duration::from_secs(300);

const PURGE_TIMEOUT: Duration = Duration::from_secs(60);

const INSTALL_LOG_MAX: usize = 4096;

fn tail(text: &str, max: usize) -> &str {
    let mut start = text.len().saturating_sub(max);
    while !text.is_char_boundary(start) {
        start += 1;
    }
    &text[start..]
}

pub(crate) fn install_log_path(output: &str) -> Option<String> {
    output.lines().rev().find_map(|line| {
        let (_, path) = line.rsplit_once("Log: ")?;
        let path = path.trim();
        (!path.is_empty()).then(|| path.to_string())
    })
}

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
        error: errors::install_failed(install_log_path(&output).as_deref()),
        log: Some(tail(&output, INSTALL_LOG_MAX).to_string()),
    }
}

#[derive(Default)]
pub(crate) struct Jobs {
    entries: Mutex<HashMap<String, Running>>,
}

struct Running {
    key: String,
    cancel: watch::Sender<bool>,
}

impl Jobs {
    fn entries(&self) -> MutexGuard<'_, HashMap<String, Running>> {
        self.entries.lock().unwrap_or_else(|p| p.into_inner())
    }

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
        .ok_or_else(errors::invalid_name)?;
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

pub(crate) async fn add(
    State(state): State<MachinesState>,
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
        return errors::probe_expired().into_response();
    };
    let Some(key) = probed
        .resolved
        .as_ref()
        .filter(|_| probed.machine.is_none())
        .map(resolved_key)
    else {
        state.probes.put_back(body.probe, probed);
        return errors::probe_expired().into_response();
    };
    let Some((id, cancelled)) = state.add_jobs.start(key.clone()) else {
        state.probes.put_back(body.probe, probed);
        return errors::duplicate_job().into_response();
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

async fn cancel(
    State(state): State<MachinesState>,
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

async fn redeploy(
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
    if let Some(resp) = super::api::updating(&state, &id) {
        return resp;
    }
    let Some((job_id, cancelled)) = state.add_jobs.start(format!("machine {id}")) else {
        return errors::duplicate_job().into_response();
    };
    let job = Job::new(job_id.clone(), state, cancelled);
    tokio::spawn(job.redeploy(row));
    (StatusCode::ACCEPTED, Json(json!({ "job": job_id }))).into_response()
}

struct Add {
    probe_id: String,
    probed: Probed,
    name: String,
    key: String,
}

enum Stop {
    NeedsPassword,
    Failed {
        error: ApiError,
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
        errors::cancelled().into()
    }

    fn is_cancelled(&self) -> bool {
        matches!(self, Stop::Failed { error, .. } if error.code == errors::cancelled().code)
    }
}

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

struct System {
    kind: RemoteKind,
    has_hub: bool,
    has_data: bool,
}

fn removal(kind: RemoteKind, had_data: bool) -> RemoteCmd {
    if had_data {
        kind.uninstall()
    } else {
        kind.purge()
    }
}

fn os_name(kind: RemoteKind) -> &'static str {
    match kind {
        RemoteKind::Linux => "linux",
        RemoteKind::Windows => "windows",
    }
}

fn reason_error(reason: Reason) -> ApiError {
    match reason {
        Reason::Timeout => errors::timeout(),
        Reason::AuthFailed => errors::auth_failed(),
        Reason::HostKeyChanged => errors::host_key_mismatch(),
        Reason::HostKeyUnknown => errors::host_key_unknown(),
        Reason::SshMissing => errors::ssh_missing(),
        Reason::Unofficial => errors::unofficial_hub(),
        Reason::Unreachable | Reason::HubMissing | Reason::StartFailed | Reason::Disconnected => {
            errors::unreachable()
        }
    }
}

fn open_error(e: OpenError) -> ApiError {
    match e {
        OpenError::NotReached { reason, .. }
        | OpenError::Offline { reason, .. }
        | OpenError::NotChecked { reason, .. } => reason_error(reason),
        OpenError::Unofficial { .. } => errors::unofficial_hub(),
        OpenError::Abandoned => errors::unreachable(),
    }
}

pub(crate) fn is_self(remote: Option<&str>, local: Option<&str>) -> bool {
    remote.is_some() && remote == local
}

pub(crate) fn dedupe_key(remote_hub_id: Option<&str>, resolved_key: &str) -> String {
    remote_hub_id.unwrap_or(resolved_key).to_string()
}

fn purges(fresh: bool, step: Step, cancelled: bool, adding: bool) -> bool {
    fresh && (cancelled || (adding && step >= Step::Hub))
}

async fn listed_as(state: &MachinesState, key: &str) -> Result<Option<String>, ApiError> {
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

const STOP_INSTALL_TIMEOUT: Duration = Duration::from_secs(30);

const REDEPLOY_CONNECT_WITHIN: Duration = Duration::from_secs(90);

async fn until_cancelled(cancelled: &mut watch::Receiver<bool>) {
    if cancelled.wait_for(|c| *c).await.is_err() {
        std::future::pending::<()>().await;
    }
}

struct Job {
    id: String,
    state: MachinesState,
    cancelled: watch::Receiver<bool>,
    step: Step,
    pinned: Option<Pinned>,
    kind: Option<RemoteKind>,
    fresh: bool,
    had_data: bool,
    opened: Mutex<Option<Opened>>,
    held: Option<String>,
    added: Option<MachineId>,
}

impl Job {
    fn new(id: String, state: MachinesState, cancelled: watch::Receiver<bool>) -> Job {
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
        self.state.bus.publish("machine.add", None, data);
    }

    fn is_cancelled(&self) -> bool {
        *self.cancelled.borrow()
    }

    fn step(&mut self, step: Step) -> Result<(), Stop> {
        if self.is_cancelled() {
            return Err(Stop::cancelled());
        }
        self.step = step;
        self.publish(json!({ "job": self.id, "step": step.name(), "status": "running" }));
        Ok(())
    }

    async fn or_cancel<T>(&self, work: impl Future<Output = T>) -> Result<T, Stop> {
        let mut cancelled = self.cancelled.clone();
        tokio::select! {
            biased;
            () = until_cancelled(&mut cancelled) => Err(Stop::cancelled()),
            done = work => Ok(done),
        }
    }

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
            if !supported(&found) {
                return Err(errors::unsupported_os().into());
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
            return Err(errors::duplicate(&name).into());
        }
        self.connect_hub(add, &pinned, system.kind, hub_id, key)
            .await
    }

    async fn redeploy_steps(&mut self, row: &MachineRow) -> Result<(), Stop> {
        self.step(Step::Connect)?;
        let target = parse_target(&row.target).map_err(|e| {
            self.log_failure("reading the target", &e);
            errors::unreachable()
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
            return Err(errors::unsupported_os().into());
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
                return Err(errors::root_user().into());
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

    /// Dropping ssh does not end the install: the remote shell does not notice.
    async fn install(&mut self, p: &Pinned, system: &System) -> Result<(), Stop> {
        if system.has_hub {
            return Ok(());
        }
        self.step(Step::Install)?;
        self.fresh = true;
        self.had_data = system.has_data;
        let base = self.state.hooks.install_base().to_string();
        let cmd = system.kind.install(&base).map_err(|e| {
            self.log_failure(&format!("the install address {base}"), &e);
            errors::install_failed(None)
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
                let stop = system.kind.stop_install();
                if let Err(e) = ssh.exec(p, &stop, STOP_INSTALL_TIMEOUT).await {
                    self.log_failure("ending the install", &e);
                }
            }
            return Err(install_error(e));
        }
        Ok(())
    }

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
                if let OpenError::NotReached { detail, .. }
                | OpenError::Offline { detail, .. }
                | OpenError::NotChecked { detail, .. } = &e
                {
                    self.log_failure("reaching the remote hub", detail);
                }
                return Err(open_error(e).into());
            }
        };
        let hub_id = match self.state.hooks.add_hub_id() {
            Some(id) => Some(id.to_string()),
            None => hub_id,
        };
        if let Some(hold) = self.state.hooks.add_hold()
            && let Ok(permit) = self.or_cancel(hold.acquire()).await?
        {
            permit.forget();
        }
        let local = self
            .state
            .db
            .call(|c| hub_base::store::hub_id(c))
            .await
            .map_err(|e| self.state.internal("read this hub's id", e))?;
        if is_self(hub_id.as_deref(), local.as_deref()) {
            return Err(errors::self_hub().into());
        }
        Ok(hub_id)
    }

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
            created_at: self.state.clock.now(),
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
            return Err(match listed_as(&self.state, &row.dedupe_key).await? {
                Some(name) => errors::duplicate(&name),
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
        if self.is_cancelled() {
            return Err(Stop::cancelled());
        }
        self.added = None;
        self.state.bus.publish(
            "machine.added",
            None,
            json!({ "id": row.id, "name": row.name }),
        );
        Ok(row.id)
    }

    async fn clean_up(&mut self, cancelled: bool, adding: bool) {
        if let Some(opened) = self.take_opened() {
            opened.close().await;
        }
        if let Some(id) = self.added.take() {
            let machines = &self.state.machines;
            machines.disconnect(&id, Reason::Disconnected).await;
            if let Err(e) = machines.launches().delete_machine(&id).await {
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

    async fn forget_host_key(&self) {
        let Some(p) = &self.pinned else {
            return;
        };
        if let Err(e) = self.state.machines.ssh().forget_host_key(&p.alias).await {
            self.log_failure("forgetting the host key", &e);
        }
    }
}
