//! The remote machines this Hub manages over SSH (PRD-33): each one's connection state, and the
//! steps that connect it.
//!
//! A connection is one long-running ssh forward to the remote hub's port. Its remote command
//! starts the remote core when it is not running and then waits for its stdin, which the forward
//! holds: a remote core the user's account cannot keep alive (no linger, or bound to the login
//! session) lives as long as this forward, which is what the warnings say. The local end of the
//! forward answers as soon as ssh listens, so the remote core is asked through it
//! (`/api/auth/state`) until it answers; only then are its `hubId` (which it reports only while
//! running), token and API read.
//!
//! A machine goes offline when its forward ends (or by `disconnect`), and when its remote core
//! stops answering through a forward that stays up ([`Machines::check_answers`], which the
//! relay asks once its socket cannot be opened again for a while). Nothing connects it again
//! by itself: only the core starting (each machine once, all at once) and `connect` do. That holds
//! while its hub updates too (`update`): the remote core is away then, but the forward is not,
//! so requests that get no answer are only tried again.
//!
//! `machine.*` events are this core's own: they go out on the local bus with the local `seq`
//! (envelope `machine` is `"local"`), and `data.id` names the machine.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

use hub_ssh::{Pinned, Secret, Ssh, SshError, parse_target};
use rusqlite::params;
use serde::Serialize;
use serde_json::Value;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use crate::log::Log;
use crate::server::Db;

pub(crate) mod add;
pub(crate) mod api;
mod cache;
pub(crate) mod forward;
pub(crate) mod probes;
pub mod relay;
mod remote;
mod rules;
#[cfg(feature = "test-hooks")]
mod testing;
mod update;

use remote::RemoteKind;
pub(crate) use remote::{Forward, HttpClient, Remote, SshRemote, http_client};
pub use update::UpdateRefused;
pub(crate) use update::update_data;

use crate::self_update::UpdateResult;

#[cfg(test)]
mod tests;

/// How long the remote core may take to answer through a new forward.
pub const START_WAIT: Duration = Duration::from_secs(30);
/// How often `GET /api/auth/state` is tried while the remote core starts.
const POLL_EVERY: Duration = Duration::from_millis(500);
/// One of those tries.
const POLL_TIMEOUT: Duration = Duration::from_secs(2);
/// `GET /api/hub` once the remote core answers.
const HUB_TIMEOUT: Duration = Duration::from_secs(10);

pub type MachineId = String;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MachineState {
    Connected,
    Connecting,
    Offline,
}

/// Why a machine is offline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    Unreachable,
    Timeout,
    AuthFailed,
    HostKeyChanged,
    HostKeyUnknown,
    HubMissing,
    StartFailed,
    SshMissing,
    Disconnected,
}

/// A row of `machines`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MachineRow {
    pub id: String,
    pub name: String,
    pub target: String,
    pub host_key_alias: String,
    pub remote_hub_id: Option<String>,
    pub dedupe_key: String,
    /// `linux` or `windows`.
    pub os: String,
    pub created_at: i64,
}

/// A machine as the API shows it. Never holds the remote token.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MachineView {
    pub id: String,
    pub name: String,
    pub target: String,
    pub os: String,
    pub state: MachineState,
    /// Only while offline.
    pub reason: Option<Reason>,
    pub actions: Vec<String>,
    pub warnings: Vec<Value>,
    /// As last known while not connected (`true` before the first connection).
    pub compatible: bool,
    pub remote_version: Option<String>,
    pub remote_api: Option<u32>,
    /// What the remote core's `GET /api/hub` lists under `features`, as last known; empty before
    /// the first connection and from a core too old to list any.
    pub features: Vec<String>,
}

/// Where requests for a machine go.
#[derive(Clone, PartialEq, Eq)]
pub enum Route {
    /// `base` is the local end of the forward (`http://127.0.0.1:<port>`); `host` the `Host`
    /// the remote core expects; `token` its bearer token.
    Up {
        base: String,
        host: String,
        token: String,
    },
    Offline,
    /// Connected, but its API is not this core's.
    Incompatible,
}

impl std::fmt::Debug for Route {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Route::Up { base, host, .. } => f
                .debug_struct("Up")
                .field("base", base)
                .field("host", host)
                .finish_non_exhaustive(),
            Route::Offline => f.write_str("Offline"),
            Route::Incompatible => f.write_str("Incompatible"),
        }
    }
}

/// Sends a message on the core's event bus (`Sessions::publish` with no session).
pub(crate) type Publish = Arc<dyn Fn(&str, Value) + Send + Sync>;

/// Why the first half of the connection steps did not give a connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OpenError {
    /// `detail` is for the log.
    Offline { reason: Reason, detail: String },
    /// The machine was disconnected or removed meanwhile; the forward is closed.
    Abandoned,
}

fn ssh_failed(e: SshError) -> OpenError {
    OpenError::Offline {
        reason: rules::reason_of(&e),
        detail: e.to_string(),
    }
}

fn start_failed(detail: impl Into<String>) -> OpenError {
    OpenError::Offline {
        reason: Reason::StartFailed,
        detail: detail.into(),
    }
}

/// The first half of the connection steps done: the forward is open, the remote core answers
/// through it, and its status, token and API were read. Becomes a machine's connection with
/// [`Machines::attach`]; dropping it ends the forward.
pub(crate) struct Opened {
    forward: Box<dyn Forward>,
    token: String,
    /// The remote core's port.
    pub remote_port: u16,
    /// `None` from a remote too old to report one.
    pub hub_id: Option<String>,
    // Nothing reads these two yet: what they mean reaches the user through `warnings`.
    #[allow(dead_code)]
    pub bound_to_session: bool,
    #[allow(dead_code)]
    pub linger: Option<bool>,
    pub api: u32,
    pub version: String,
    pub features: Vec<String>,
    pub warnings: Vec<Value>,
}

impl Opened {
    /// Ends the forward, for a caller that does not attach it.
    pub(crate) async fn close(self) {
        self.forward.close().await;
    }
}

impl std::fmt::Debug for Opened {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Opened")
            .field("local_port", &self.forward.local_port())
            .field("remote_port", &self.remote_port)
            .field("hub_id", &self.hub_id)
            .field("api", &self.api)
            .field("version", &self.version)
            .finish_non_exhaustive()
    }
}

/// A connected machine's forward, ended through `stop`; `watcher` owns it.
struct Link {
    base: String,
    host: String,
    token: String,
    /// The forward's local end, which `base` names.
    local_port: u16,
    /// The remote core's port, which `host` names.
    remote_port: u16,
    stop: oneshot::Sender<()>,
    watcher: JoinHandle<()>,
}

impl Link {
    /// Ends the forward and waits until it has.
    async fn end(self) {
        let _ = self.stop.send(());
        let _ = self.watcher.await;
    }
}

struct Entry {
    row: MachineRow,
    state: MachineState,
    reason: Option<Reason>,
    warnings: Vec<Value>,
    compatible: bool,
    remote_version: Option<String>,
    remote_api: Option<u32>,
    features: Vec<String>,
    /// The connection attempt the entry belongs to: every `connect`, `disconnect` and
    /// `attach` takes a new one, and an attempt whose number is no longer here gives up.
    generation: u64,
    link: Option<Link>,
    /// The remote hub's update (PRD-35): `Running` from `update` until its result, which then
    /// stays until the next `update`. Losing the connection while it runs forgets it.
    update: Option<UpdateResult>,
    /// A running update was forgotten that way: the next connection asks the remote core how
    /// it stands ([`Machines::pick_up_lost_update`]).
    update_lost: bool,
    /// How many rereads after a remote restart were started; only the last one counts.
    rereads: u64,
    /// Connected by `connect_for_test`: its token comes from `set_token_for_test`.
    #[cfg(feature = "test-hooks")]
    for_test: bool,
}

impl Entry {
    fn new(row: MachineRow) -> Entry {
        Entry {
            row,
            state: MachineState::Offline,
            reason: None,
            warnings: Vec::new(),
            compatible: true,
            remote_version: None,
            remote_api: None,
            features: Vec::new(),
            generation: 0,
            link: None,
            update: None,
            update_lost: false,
            rereads: 0,
            #[cfg(feature = "test-hooks")]
            for_test: false,
        }
    }

    fn view(&self) -> MachineView {
        let offline = self.state == MachineState::Offline;
        let reason = if offline { self.reason } else { None };
        MachineView {
            id: self.row.id.clone(),
            name: self.row.name.clone(),
            target: self.row.target.clone(),
            os: self.row.os.clone(),
            state: self.state,
            reason,
            actions: if offline {
                rules::actions(reason)
            } else {
                Vec::new()
            },
            warnings: self.warnings.clone(),
            compatible: self.compatible,
            remote_version: self.remote_version.clone(),
            remote_api: self.remote_api,
            features: self.features.clone(),
        }
    }

    fn go_offline(&mut self, reason: Reason) -> Option<Link> {
        self.state = MachineState::Offline;
        self.reason = Some(reason);
        self.warnings.clear();
        self.forget_running_update();
        self.link.take()
    }

    /// The connection an update runs through is gone: it is followed no more and has no result
    /// here (PRD-35 decision 19).
    fn forget_running_update(&mut self) {
        if self.update == Some(UpdateResult::Running) {
            self.update = None;
            self.update_lost = true;
        }
    }
}

/// `data` of `machine.state`: the view without what only the list shows.
fn state_data(view: MachineView) -> Value {
    let mut data = serde_json::to_value(view).unwrap_or_default();
    if let Some(obj) = data.as_object_mut() {
        for key in ["name", "target", "os"] {
            obj.remove(key);
        }
    }
    data
}

fn pinned_of(row: &MachineRow) -> Result<Pinned, SshError> {
    Ok(Pinned {
        target: parse_target(&row.target)?,
        alias: row.host_key_alias.clone(),
    })
}

/// The token file as read: one line, maybe with a byte order mark (PowerShell).
fn clean_token(raw: &str) -> String {
    raw.trim().trim_start_matches('\u{feff}').trim().to_string()
}

#[derive(Default)]
struct Table {
    entries: HashMap<MachineId, Entry>,
    /// The last generation handed out, for every machine: a removed machine added again
    /// never meets an old attempt's number.
    generation: u64,
    /// The token `refresh_token` reads next for a machine of `connect_for_test`.
    #[cfg(feature = "test-hooks")]
    next_tokens: HashMap<MachineId, String>,
}

impl Table {
    fn next_generation(&mut self) -> u64 {
        self.generation += 1;
        self.generation
    }
}

struct Inner {
    table: Mutex<Table>,
    remote: Arc<dyn Remote>,
    ssh: Ssh,
    http: HttpClient,
    db: Db,
    log: Log,
    publish: Publish,
    start_wait: Duration,
}

impl Inner {
    fn table(&self) -> MutexGuard<'_, Table> {
        self.table.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Called with the table locked, so the events go out in the order the states changed.
    fn emit(&self, entry: &Entry) {
        (self.publish)("machine.state", state_data(entry.view()));
    }

    fn is_current(&self, id: &str, generation: u64) -> bool {
        self.table()
            .entries
            .get(id)
            .is_some_and(|e| e.generation == generation)
    }

    /// The forward of a connected machine ended by itself.
    fn on_closed(&self, id: &str, generation: u64, e: &SshError) {
        let mut table = self.table();
        let Some(entry) = table.entries.get_mut(id) else {
            return;
        };
        if entry.generation != generation || entry.state != MachineState::Connected {
            return;
        }
        let reason = rules::ended_reason(e);
        self.log
            .info(&format!("Machine {} went offline: {e}", entry.row.name));
        // The watcher calling this owns the forward; dropping its handle does not stop it.
        drop(entry.go_offline(reason));
        self.emit(entry);
    }
}

/// The machines and their connections. Cheap to clone; the clones share everything.
#[derive(Clone)]
pub struct Machines {
    inner: Arc<Inner>,
}

/// The settings [`Machines::new`] takes besides the rows.
pub(crate) struct Setup {
    pub remote: Arc<dyn Remote>,
    pub ssh: Ssh,
    pub http: HttpClient,
    pub db: Db,
    pub log: Log,
    pub publish: Publish,
    pub start_wait: Duration,
}

/// Every row of `machines`.
pub(crate) async fn load(db: &Db) -> Result<Vec<MachineRow>, String> {
    db.call(|conn| {
        let mut stmt = conn.prepare(
            "SELECT id, name, target, host_key_alias, remote_hub_id, dedupe_key, os, created_at
             FROM machines",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(MachineRow {
                id: r.get(0)?,
                name: r.get(1)?,
                target: r.get(2)?,
                host_key_alias: r.get(3)?,
                remote_hub_id: r.get(4)?,
                dedupe_key: r.get(5)?,
                os: r.get(6)?,
                created_at: r.get(7)?,
            })
        })?;
        rows.collect()
    })
    .await
}

impl Machines {
    pub(crate) fn new(rows: Vec<MachineRow>, setup: Setup) -> Machines {
        let table = Table {
            entries: rows
                .into_iter()
                .map(|row| (row.id.clone(), Entry::new(row)))
                .collect(),
            ..Table::default()
        };
        Machines {
            inner: Arc::new(Inner {
                table: Mutex::new(table),
                remote: setup.remote,
                ssh: setup.ssh,
                http: setup.http,
                db: setup.db,
                log: setup.log,
                publish: setup.publish,
                start_wait: setup.start_wait,
            }),
        }
    }

    /// The SSH calls of this core, for the machine routes and adding machines.
    pub(crate) fn ssh(&self) -> &Ssh {
        &self.inner.ssh
    }

    /// Sends a message on the core's event bus, as `machine.*` events go.
    pub(crate) fn publish(&self, kind: &str, data: Value) {
        (self.inner.publish)(kind, data);
    }

    /// The core's HTTP client for the forwards.
    pub(crate) fn http(&self) -> &HttpClient {
        &self.inner.http
    }

    /// Every machine, oldest first.
    pub fn list(&self) -> Vec<MachineView> {
        let table = self.inner.table();
        let mut entries: Vec<&Entry> = table.entries.values().collect();
        entries.sort_by(|a, b| (a.row.created_at, &a.row.id).cmp(&(b.row.created_at, &b.row.id)));
        entries.into_iter().map(Entry::view).collect()
    }

    /// One machine as the list shows it.
    pub fn get(&self, id: &MachineId) -> Option<MachineView> {
        self.inner.table().entries.get(id).map(Entry::view)
    }

    /// The row of a machine on the list, as the list holds it.
    pub(crate) fn row(&self, id: &MachineId) -> Option<MachineRow> {
        self.inner.table().entries.get(id).map(|e| e.row.clone())
    }

    /// Connects every machine, all at once, each in its own task.
    pub(crate) fn connect_all(&self) {
        let ids: Vec<MachineId> = self.inner.table().entries.keys().cloned().collect();
        for id in ids {
            let machines = self.clone();
            tokio::spawn(async move { machines.connect(&id).await });
        }
    }

    /// Runs the connection steps. Returns at once when the machine is connecting or connected
    /// already (it does not wait for that attempt), or not on the list.
    pub async fn connect(&self, id: &MachineId) {
        if let Some((row, generation)) = self.begin(id) {
            self.steps(id, row, generation).await;
        }
    }

    /// [`Machines::connect`] after putting the hub's key on the machine for its login account
    /// with `password` (the keys were refused). The machine is connecting meanwhile; when the
    /// key cannot be put there, it goes offline for that reason (a wrong password is
    /// `auth_failed`). The password goes nowhere else.
    pub(crate) async fn connect_with_password(&self, id: &MachineId, password: Secret) {
        let Some((row, generation)) = self.begin(id) else {
            return;
        };
        let installed = match pinned_of(&row) {
            Ok(p) => {
                let os = rules::remote_os(&row.os);
                self.inner.ssh.install_key(&p, password, &os).await
            }
            Err(e) => Err(e),
        };
        match installed {
            Ok(()) if self.inner.is_current(id, generation) => {
                self.steps(id, row, generation).await;
            }
            Ok(()) => {}
            Err(e) => self.fail(id, generation, ssh_failed(e)),
        }
    }

    /// Makes an offline machine connecting under a new generation; `None` when it is not
    /// offline or not on the list.
    fn begin(&self, id: &MachineId) -> Option<(MachineRow, u64)> {
        let mut table = self.inner.table();
        let generation = table.next_generation();
        match table.entries.get_mut(id) {
            Some(entry) if entry.state == MachineState::Offline => {
                entry.generation = generation;
                entry.state = MachineState::Connecting;
                entry.reason = None;
                entry.warnings.clear();
                self.inner.emit(entry);
                Some((entry.row.clone(), generation))
            }
            _ => None,
        }
    }

    /// The attempt `generation` failed: the machine goes offline, unless another attempt
    /// took over.
    fn fail(&self, id: &MachineId, generation: u64, e: OpenError) {
        let OpenError::Offline { reason, detail } = e else {
            return;
        };
        let mut table = self.inner.table();
        if let Some(entry) = table.entries.get_mut(id)
            && entry.generation == generation
        {
            self.inner.log.info(&format!(
                "Couldn't connect to machine {}: {detail}",
                entry.row.name
            ));
            drop(entry.go_offline(reason));
            self.inner.emit(entry);
        }
    }

    /// The connection steps of the attempt `generation`, begun by [`Machines::begin`].
    async fn steps(&self, id: &MachineId, row: MachineRow, generation: u64) {
        let inner = Arc::clone(&self.inner);
        let wanted_id = id.clone();
        let wanted = move || inner.is_current(&wanted_id, generation);
        let opened = match pinned_of(&row) {
            Ok(p) => self.open_while(&p, &row.os, &wanted).await,
            Err(e) => Err(ssh_failed(e)),
        };
        match opened {
            Ok(opened) => self.attach_as(id, opened, Some(generation)).await,
            Err(e) => self.fail(id, generation, e),
        }
    }

    /// Takes the machine offline for `reason`, ending its forward (or the attempt to connect).
    pub async fn disconnect(&self, id: &MachineId, reason: Reason) {
        let link = {
            let mut table = self.inner.table();
            let generation = table.next_generation();
            let Some(entry) = table.entries.get_mut(id) else {
                return;
            };
            entry.generation = generation;
            let changed = entry.state != MachineState::Offline || entry.reason != Some(reason);
            let link = entry.go_offline(reason);
            if changed {
                self.inner.emit(entry);
            }
            link
        };
        if let Some(link) = link {
            link.end().await;
        }
    }

    /// Asks the remote core of a connected machine whether it still answers through the forward
    /// (`GET /api/auth/state`, any answer will do). When it does not, the machine goes offline
    /// (`disconnected`) and the forward ends: a remote core stopped on the remote leaves the
    /// forward up, and only connecting starts it again. Returns `false` when it took the
    /// machine offline. Asks nothing while the machine's hub updates (its core is away then)
    /// or while it is not connected.
    pub(crate) async fn check_answers(&self, id: &MachineId) -> bool {
        let found = {
            let table = self.inner.table();
            table.entries.get(id).and_then(|e| match &e.link {
                Some(link)
                    if e.state == MachineState::Connected
                        && e.update != Some(UpdateResult::Running) =>
                {
                    Some((e.generation, link.local_port, link.host.clone()))
                }
                _ => None,
            })
        };
        let Some((generation, local_port, host)) = found else {
            return true;
        };
        let answer = self
            .inner
            .remote
            .get(
                local_port,
                &host,
                crate::auth::STATE_PATH,
                None,
                POLL_TIMEOUT,
            )
            .await;
        let Err(detail) = answer else {
            return true;
        };
        let link = {
            let mut table = self.inner.table();
            let next = table.next_generation();
            let Some(entry) = table.entries.get_mut(id) else {
                return true;
            };
            if entry.generation != generation
                || entry.state != MachineState::Connected
                || entry.update == Some(UpdateResult::Running)
            {
                return true;
            }
            self.inner.log.info(&format!(
                "Machine {} went offline: its core does not answer: {detail}",
                entry.row.name
            ));
            entry.generation = next;
            let link = entry.go_offline(Reason::Disconnected);
            self.inner.emit(entry);
            link
        };
        if let Some(link) = link {
            // Not awaited: the caller may be the relay task, which going offline ends.
            tokio::spawn(link.end());
        }
        false
    }

    pub fn route(&self, id: &MachineId) -> Route {
        let table = self.inner.table();
        match table.entries.get(id) {
            Some(Entry {
                state: MachineState::Connected,
                compatible,
                link: Some(link),
                ..
            }) => {
                if *compatible {
                    Route::Up {
                        base: link.base.clone(),
                        host: link.host.clone(),
                        token: link.token.clone(),
                    }
                } else {
                    Route::Incompatible
                }
            }
            _ => Route::Offline,
        }
    }

    /// Reads the remote token file again (the remote core restarted with a new one); `true`
    /// when it was read and the machine is still connected. Never changes the state.
    pub async fn refresh_token(&self, id: &MachineId) -> bool {
        let found = {
            let table = self.inner.table();
            table.entries.get(id).and_then(|e| {
                (e.state == MachineState::Connected && e.link.is_some())
                    .then(|| (e.generation, e.row.clone()))
            })
        };
        let Some((generation, row)) = found else {
            return false;
        };
        #[cfg(feature = "test-hooks")]
        if let Some(read) = self.token_for_test(id) {
            return read;
        }
        let Ok(p) = pinned_of(&row) else {
            return false;
        };
        let read = self
            .inner
            .remote
            .exec(&p, &RemoteKind::of(&row.os).token())
            .await;
        let token = match read {
            Ok(out) => clean_token(&out.stdout),
            Err(e) => {
                self.inner.log.info(&format!(
                    "Couldn't read the token of machine {}: {e}",
                    row.name
                ));
                return false;
            }
        };
        if token.is_empty() {
            return false;
        }
        let mut table = self.inner.table();
        match table.entries.get_mut(id) {
            Some(Entry {
                generation: g,
                state: MachineState::Connected,
                link: Some(link),
                ..
            }) if *g == generation => {
                link.token = token;
                true
            }
            _ => false,
        }
    }

    /// Adds a machine to the list, offline; the database row is the caller's.
    pub fn insert(&self, row: MachineRow) {
        let mut table = self.inner.table();
        match table.entries.get_mut(&row.id) {
            Some(entry) => entry.row = row,
            None => {
                table.entries.insert(row.id.clone(), Entry::new(row));
            }
        }
    }

    /// Takes the machine off the list and ends its forward (in the background); the database
    /// row is the caller's.
    pub fn remove(&self, id: &MachineId) {
        let removed = self.inner.table().entries.remove(id);
        if let Some(Entry {
            link: Some(link), ..
        }) = removed
        {
            let _ = link.stop.send(());
        }
    }

    /// Changes the name on the list; the database row is the caller's.
    pub fn rename(&self, id: &MachineId, name: &str) {
        if let Some(entry) = self.inner.table().entries.get_mut(id) {
            entry.row.name = name.to_string();
        }
    }

    /// Changes the host key alias on the list (a new host key was accepted); the database row
    /// is the caller's.
    pub(crate) fn set_host_key_alias(&self, id: &MachineId, alias: &str) {
        if let Some(entry) = self.inner.table().entries.get_mut(id) {
            entry.row.host_key_alias = alias.to_string();
        }
    }

    /// Ends every forward and waits until they have (the core is stopping).
    pub async fn shutdown(&self) {
        let links: Vec<Link> = {
            let mut table = self.inner.table();
            let generation = table.next_generation();
            table
                .entries
                .values_mut()
                .filter_map(|e| {
                    e.generation = generation;
                    e.forget_running_update();
                    e.link.take()
                })
                .collect()
        };
        let ending: Vec<JoinHandle<()>> = links
            .into_iter()
            .map(|link| tokio::spawn(link.end()))
            .collect();
        for end in ending {
            let _ = end.await;
        }
    }

    /// The first half of the connection steps, for a machine not on the list yet (adding one):
    /// see [`Opened`].
    pub(crate) async fn open(&self, p: &Pinned, os: &str) -> Result<Opened, OpenError> {
        self.open_while(p, os, &|| true).await
    }

    /// The second half: `opened` becomes the connection of machine `id` (on the list), which
    /// is then connected; any attempt to connect it that is under way gives up.
    pub(crate) async fn attach(&self, id: &MachineId, opened: Opened) {
        self.attach_as(id, opened, None).await;
    }

    /// The steps up to a connection. `wanted` is asked after each one; once it says no, the
    /// forward is closed and the steps give up.
    async fn open_while(
        &self,
        p: &Pinned,
        os: &str,
        wanted: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<Opened, OpenError> {
        let kind = RemoteKind::of(os);
        let remote = &self.inner.remote;
        let first = remote.exec(p, &kind.status()).await.map_err(ssh_failed)?;
        still(wanted)?;
        let port = rules::parse_status(&first.stdout)
            .and_then(|s| s.port)
            .ok_or_else(|| {
                start_failed(format!(
                    "no port in the remote status: {}",
                    first.stdout.trim()
                ))
            })?;
        let forward = remote
            .forward(p, port, &kind.hold())
            .await
            .map_err(ssh_failed)?;
        if !wanted() {
            forward.close().await;
            return Err(OpenError::Abandoned);
        }
        let local_port = forward.local_port();
        match self.through(p, kind, port, local_port, wanted).await {
            Ok(through) => Ok(Opened {
                forward,
                token: through.token,
                remote_port: port,
                hub_id: through.status.hub_id,
                bound_to_session: through.status.bound_to_session,
                linger: through.status.linger,
                api: through.api,
                version: through.version,
                features: through.features,
                warnings: through.warnings,
            }),
            Err(e) => {
                forward.close().await;
                Err(e)
            }
        }
    }

    /// The steps through an open forward.
    async fn through(
        &self,
        p: &Pinned,
        kind: RemoteKind,
        remote_port: u16,
        local_port: u16,
        wanted: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<Through, OpenError> {
        let remote = &self.inner.remote;
        let host = format!("127.0.0.1:{remote_port}");
        // The local end answers as soon as ssh listens, whether the remote core runs or not.
        let deadline = tokio::time::Instant::now() + self.inner.start_wait;
        loop {
            let answer = remote
                .get(
                    local_port,
                    &host,
                    crate::auth::STATE_PATH,
                    None,
                    POLL_TIMEOUT,
                )
                .await;
            still(wanted)?;
            if matches!(answer, Ok((200, _))) {
                break;
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(start_failed("the remote core did not answer in time"));
            }
            tokio::time::sleep(POLL_EVERY).await;
        }
        // Read now, not before: the remote reports its hubId only while its core runs.
        let status = remote.exec(p, &kind.status()).await.map_err(ssh_failed)?;
        still(wanted)?;
        let status = rules::parse_status(&status.stdout)
            .ok_or_else(|| start_failed("the remote status is not JSON"))?;
        let token = remote.exec(p, &kind.token()).await.map_err(ssh_failed)?;
        still(wanted)?;
        let token = clean_token(&token.stdout);
        if token.is_empty() {
            return Err(start_failed("the remote token file is empty"));
        }
        let hub = remote
            .get(
                local_port,
                &host,
                crate::hub::HUB_PATH,
                Some(&token),
                HUB_TIMEOUT,
            )
            .await;
        still(wanted)?;
        let (api, version, features) = match hub {
            Ok((200, body)) => {
                parse_hub(&body).ok_or_else(|| start_failed("GET /api/hub answered without api"))?
            }
            Ok((code, _)) => return Err(start_failed(format!("GET /api/hub answered {code}"))),
            Err(e) => return Err(start_failed(format!("GET /api/hub: {e}"))),
        };
        let user = if status.linger == Some(false) {
            let user = remote.login_user(&p.target).await.unwrap_or_default();
            still(wanted)?;
            user
        } else {
            String::new()
        };
        Ok(Through {
            warnings: rules::warnings(status.linger, status.bound_to_session, &user),
            status,
            token,
            api,
            version,
            features,
        })
    }

    async fn attach_as(&self, id: &MachineId, opened: Opened, generation: Option<u64>) {
        let row = self.inner.table().entries.get(id).map(|e| e.row.clone());
        let Some(row) = row else {
            opened.close().await;
            return;
        };
        let stored_hub_id = self.store_hub_id(&row, opened.hub_id.as_deref()).await;
        match self.install(id, opened, generation, stored_hub_id) {
            Some(refused) => refused.close().await,
            None => self.pick_up_lost_update(id),
        }
    }

    /// Records `hub_id` as the machine's when it is another than `row`'s: the remote hub was
    /// installed again (purged first), and it is the same machine. Returns it once recorded;
    /// the list's row is the caller's to change.
    async fn store_hub_id(&self, row: &MachineRow, hub_id: Option<&str>) -> Option<String> {
        let hub_id = hub_id.filter(|h| row.remote_hub_id.as_deref() != Some(*h))?;
        let (stored, row_id) = (hub_id.to_string(), row.id.clone());
        let result = self
            .inner
            .db
            .call(move |conn| {
                conn.execute(
                    "UPDATE machines SET remote_hub_id = ?1, dedupe_key = ?1 WHERE id = ?2",
                    params![stored, row_id],
                )
            })
            .await;
        match result {
            Ok(_) => Some(hub_id.to_string()),
            // Most likely another machine is that same hub (dedupe_key is UNIQUE).
            Err(e) => {
                self.inner.log.error(&format!(
                    "Couldn't record the new hub id of machine {}: {e}",
                    row.name
                ));
                None
            }
        }
    }

    /// The remote core restarted while the machine stays connected (the relay saw another
    /// `run`): maybe another version, or the hub installed again. Reads what connecting reads
    /// through the forward again, in the background, and says what changed with
    /// `machine.state`. Not while its hub updates: the update reads it again when it ends.
    /// When the steps fail the machine stays as it is; the relay finds a core that does not
    /// answer.
    pub(crate) fn reread_after_restart(&self, id: &MachineId) {
        let machines = self.clone();
        let id = id.clone();
        tokio::spawn(async move { machines.reread_remote(&id).await });
    }

    async fn reread_remote(&self, id: &MachineId) {
        // A core that restarts again meanwhile starts another reread, which wins: this one
        // could otherwise put the older core's version back.
        let ticket = {
            let mut table = self.inner.table();
            let Some(entry) = table.entries.get_mut(id) else {
                return;
            };
            entry.rereads += 1;
            entry.rereads
        };
        let Some(reach) = self.inner.connected_reach(id) else {
            return;
        };
        let generation = reach.generation;
        let inner = Arc::clone(&self.inner);
        let wanted_id = id.clone();
        let wanted = move || inner.latest_reread(&wanted_id, generation, ticket);
        let reread = match self.reread(&reach, &wanted).await {
            Ok(reread) => reread,
            Err(OpenError::Abandoned) => return,
            Err(OpenError::Offline { detail, .. }) => {
                self.inner.log.info(&format!(
                    "Couldn't read machine {} again after its core restarted: {detail}",
                    reach.row.name
                ));
                return;
            }
        };
        let stored_hub_id = self
            .store_hub_id(&reach.row, reread.hub_id.as_deref())
            .await;
        let mut table = self.inner.table();
        let Some(entry) = table.entries.get_mut(id) else {
            return;
        };
        if let Some(hub_id) = stored_hub_id {
            entry.row.dedupe_key = hub_id.clone();
            entry.row.remote_hub_id = Some(hub_id);
        }
        if !Inner::not_updating_entry(entry, generation) || entry.rereads != ticket {
            return;
        }
        let before = entry.view();
        if let (Some(token), Some(link)) = (reread.token, entry.link.as_mut()) {
            link.token = token;
        }
        if let Some(warnings) = reread.warnings {
            entry.warnings = warnings;
        }
        entry.compatible = rules::compatible(reread.api);
        entry.remote_version = Some(reread.version);
        entry.remote_api = Some(reread.api);
        entry.features = reread.features;
        if entry.view() != before {
            self.inner.emit(entry);
        }
    }

    /// Makes `opened` the connection of `id`, unless the machine is gone or (with
    /// `generation`) another attempt took over; then it is given back.
    fn install(
        &self,
        id: &MachineId,
        opened: Opened,
        generation: Option<u64>,
        stored_hub_id: Option<String>,
    ) -> Option<Opened> {
        let mut table = self.inner.table();
        let attach_generation = match generation {
            Some(g) => g,
            None => table.next_generation(),
        };
        let Some(entry) = table.entries.get_mut(id) else {
            return Some(opened);
        };
        if let Some(hub_id) = stored_hub_id {
            entry.row.dedupe_key = hub_id.clone();
            entry.row.remote_hub_id = Some(hub_id);
        }
        if generation.is_some_and(|g| g != entry.generation) {
            return Some(opened);
        }
        let Opened {
            mut forward,
            token,
            remote_port,
            api,
            version,
            features,
            warnings,
            ..
        } = opened;
        let (stop, stopped) = oneshot::channel::<()>();
        let weak: Weak<Inner> = Arc::downgrade(&self.inner);
        let watched_id = id.clone();
        let local_port = forward.local_port();
        let base = format!("http://127.0.0.1:{local_port}");
        let watcher = tokio::spawn(async move {
            let ended = tokio::select! {
                e = forward.closed() => Some(e),
                // Sent, or the link dropped: either way the forward is no longer wanted.
                _ = stopped => None,
            };
            match ended {
                Some(e) => {
                    if let Some(inner) = weak.upgrade() {
                        inner.on_closed(&watched_id, attach_generation, &e);
                    }
                }
                None => forward.close().await,
            }
        });
        entry.generation = attach_generation;
        entry.state = MachineState::Connected;
        entry.reason = None;
        entry.warnings = warnings;
        entry.compatible = rules::compatible(api);
        entry.remote_version = Some(version);
        entry.remote_api = Some(api);
        entry.features = features;
        // A running update followed the forward this one replaces.
        entry.forget_running_update();
        #[cfg(feature = "test-hooks")]
        {
            entry.for_test = false;
        }
        entry.link = Some(Link {
            base,
            host: format!("127.0.0.1:{remote_port}"),
            token,
            local_port,
            remote_port,
            stop,
            watcher,
        });
        self.inner.emit(entry);
        None
    }
}

/// What the steps through the forward read.
struct Through {
    status: rules::RemoteStatus,
    token: String,
    api: u32,
    version: String,
    features: Vec<String>,
    warnings: Vec<Value>,
}

fn still(wanted: &(dyn Fn() -> bool + Send + Sync)) -> Result<(), OpenError> {
    if wanted() {
        Ok(())
    } else {
        Err(OpenError::Abandoned)
    }
}

/// `api`, `version` and `features` of `GET /api/hub`. A core older than `features` has none;
/// anything there that is not a string is skipped.
fn parse_hub(body: &[u8]) -> Option<(u32, String, Vec<String>)> {
    let value: Value = serde_json::from_slice(body).ok()?;
    let api = u32::try_from(value.get("api")?.as_u64()?).ok()?;
    let version = value
        .get("version")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let features = value
        .get("features")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    Some((api, version, features))
}
