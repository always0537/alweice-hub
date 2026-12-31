//! A remote core the user's account cannot keep alive (no linger, or bound to the login
//! session) lives only as long as the forward.
//!
//! ssh does not share connections, so the data link is another TCP connection.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

use hub_base::Db;
use hub_base::clock::Clock;
use hub_base::log::Log;
use hub_ssh::{Pinned, Secret, Ssh, SshError, parse_target};
use rusqlite::params;
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::{oneshot, watch};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::launches::Launches;
use crate::push::updates::UpdateEnded;

pub(crate) mod add;
pub(crate) mod api;
pub(crate) mod cache;
pub mod datalink;
pub mod forward;
pub(crate) mod paths;
pub(crate) mod probes;
pub mod relay;
mod remote;
mod rules;
mod socket;
#[cfg(feature = "test-hooks")]
mod testing;
mod update;

use remote::RemoteKind;
pub(crate) use remote::{Forward, HttpClient, Remote, SshRemote, http_client};
pub use update::UpdateRefused;
pub(crate) use update::{NotPressed, update_data};

use crate::self_update::{Release, UpdateResult, Updater};

#[cfg(test)]
pub(crate) mod tests;

pub const START_WAIT: Duration = Duration::from_secs(30);
const POLL_EVERY: Duration = Duration::from_millis(500);
const POLL_TIMEOUT: Duration = Duration::from_secs(2);
const HUB_TIMEOUT: Duration = Duration::from_secs(10);
const RELEASE_TIMEOUT: Duration = Duration::from_secs(20);

pub type MachineId = String;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MachineState {
    Connected,
    Connecting,
    Offline,
}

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
    Unofficial,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MachineRow {
    pub id: String,
    pub name: String,
    pub target: String,
    pub host_key_alias: String,
    pub remote_hub_id: Option<String>,
    pub dedupe_key: String,
    pub os: String,
    pub created_at: i64,
    pub trusted_build: Option<String>,
}

/// Never holds the remote token.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MachineView {
    pub id: String,
    pub name: String,
    pub target: String,
    pub os: String,
    pub state: MachineState,
    pub reason: Option<Reason>,
    pub actions: Vec<String>,
    pub warnings: Vec<Value>,
    pub compatible: bool,
    pub remote_version: Option<String>,
    pub remote_api: Option<u32>,
    pub features: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub held_build: Option<String>,
}

#[derive(Clone, PartialEq, Eq)]
pub enum Route {
    Up {
        base: String,
        host: String,
        token: String,
    },
    Offline,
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

pub(crate) type Publish = Arc<dyn Fn(&str, Value) + Send + Sync>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OpenError {
    Offline {
        reason: Reason,
        detail: String,
    },
    NotChecked {
        reason: Reason,
        detail: String,
    },
    Unofficial {
        build: String,
        hub_id: Option<String>,
        detail: String,
    },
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

pub(crate) struct Opened {
    forward: Box<dyn Forward>,
    data: Option<Box<dyn Forward>>,
    token: String,
    pub remote_port: u16,
    pub hub_id: Option<String>,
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
    pub(crate) async fn close(self) {
        close_both(self.forward, self.data).await;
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

async fn close_both(forward: Box<dyn Forward>, data: Option<Box<dyn Forward>>) {
    match data {
        Some(data) => {
            tokio::join!(forward.close(), data.close());
        }
        None => forward.close().await,
    }
}

struct DataTunnel {
    local_port: u16,
    serial: u64,
    stop: oneshot::Sender<()>,
    watcher: JoinHandle<()>,
}

impl DataTunnel {
    async fn end(self) {
        let _ = self.stop.send(());
        let _ = self.watcher.await;
    }
}

struct Link {
    base: String,
    host: String,
    token: String,
    local_port: u16,
    remote_port: u16,
    stop: oneshot::Sender<()>,
    watcher: JoinHandle<()>,
    data: Option<DataTunnel>,
}

impl Link {
    async fn end(self) {
        let _ = self.stop.send(());
        match self.data {
            Some(data) => {
                let _ = tokio::join!(self.watcher, data.end());
            }
            None => {
                let _ = self.watcher.await;
            }
        }
    }

    fn stop(self) {
        let _ = self.stop.send(());
        if let Some(data) = self.data {
            let _ = data.stop.send(());
        }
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
    generation: u64,
    link: Option<Link>,
    held_build: Option<String>,
    update: Option<UpdateResult>,
    update_lost: bool,
    rereads: u64,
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
            held_build: None,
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
            held_build: self.held_build.clone(),
        }
    }

    fn is_followed(&self) -> bool {
        self.update.as_ref().is_some_and(UpdateResult::is_followed)
    }

    fn is_installing(&self) -> bool {
        self.update
            .as_ref()
            .is_some_and(UpdateResult::is_installing)
    }

    fn go_offline(&mut self, reason: Reason) -> Option<Link> {
        self.state = MachineState::Offline;
        self.reason = Some(reason);
        self.held_build = None;
        self.warnings.clear();
        self.forget_running_update();
        self.link.take()
    }

    fn forget_running_update(&mut self) {
        if self.is_followed() {
            self.update = None;
            self.update_lost = true;
        }
    }
}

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

/// PowerShell may put a byte order mark in front.
fn clean_token(raw: &str) -> String {
    raw.trim().trim_start_matches('\u{feff}').trim().to_string()
}

#[derive(Default)]
struct Table {
    entries: HashMap<MachineId, Entry>,
    generation: u64,
    #[cfg(feature = "test-hooks")]
    next_tokens: HashMap<MachineId, String>,
    data_serial: u64,
}

impl Table {
    fn in_order(&self) -> Vec<&Entry> {
        let mut entries: Vec<&Entry> = self.entries.values().collect();
        entries.sort_by(|a, b| (a.row.created_at, &a.row.id).cmp(&(b.row.created_at, &b.row.id)));
        entries
    }

    fn next_generation(&mut self) -> u64 {
        self.generation += 1;
        self.generation
    }

    fn next_data_serial(&mut self) -> u64 {
        self.data_serial += 1;
        self.data_serial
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
    data_links: bool,
    releases: Option<Arc<dyn Updater>>,
    launches: Launches,
    first_tries: Mutex<HashMap<MachineId, CancellationToken>>,
    changes: watch::Sender<()>,
    clock: Arc<dyn Clock>,
    update_ended: UpdateEnded,
}

impl Inner {
    fn table(&self) -> MutexGuard<'_, Table> {
        self.table.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn emit(&self, entry: &Entry) {
        (self.publish)("machine.state", state_data(entry.view()));
        self.changes.send_replace(());
    }

    fn is_current(&self, id: &str, generation: u64) -> bool {
        self.table()
            .entries
            .get(id)
            .is_some_and(|e| e.generation == generation)
    }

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
        drop(entry.go_offline(reason));
        self.emit(entry);
    }

    fn on_data_closed(&self, id: &str, generation: u64, serial: u64, e: &SshError) {
        let mut table = self.table();
        let Some(entry) = table.entries.get_mut(id) else {
            return;
        };
        if entry.generation != generation {
            return;
        }
        let Some(link) = entry.link.as_mut() else {
            return;
        };
        if link.data.as_ref().is_some_and(|d| d.serial == serial) {
            link.data = None;
            self.log.info(&format!(
                "The data link of machine {} ended: {e}",
                entry.row.name
            ));
        }
    }
}

fn watch_data(
    inner: &Arc<Inner>,
    id: &MachineId,
    generation: u64,
    serial: u64,
    mut forward: Box<dyn Forward>,
) -> DataTunnel {
    let (stop, stopped) = oneshot::channel::<()>();
    let weak: Weak<Inner> = Arc::downgrade(inner);
    let watched_id = id.clone();
    let local_port = forward.local_port();
    let watcher = tokio::spawn(async move {
        let ended = tokio::select! {
            e = forward.closed() => Some(e),
            _ = stopped => None,
        };
        match ended {
            Some(e) => {
                if let Some(inner) = weak.upgrade() {
                    inner.on_data_closed(&watched_id, generation, serial, &e);
                }
            }
            None => forward.close().await,
        }
    });
    DataTunnel {
        local_port,
        serial,
        stop,
        watcher,
    }
}

#[derive(Clone)]
pub struct Machines {
    inner: Arc<Inner>,
}

pub(crate) struct Setup {
    pub remote: Arc<dyn Remote>,
    pub ssh: Ssh,
    pub http: HttpClient,
    pub db: Db,
    pub log: Log,
    pub clock: Arc<dyn Clock>,
    pub followed: Vec<MachineId>,
    pub update_ended: UpdateEnded,
    pub publish: Publish,
    pub start_wait: Duration,
    pub data_links: bool,
    pub releases: Option<Arc<dyn Updater>>,
}

pub(crate) async fn load(db: &Db) -> Result<Vec<MachineRow>, String> {
    db.call(|conn| {
        let mut stmt = conn.prepare(
            "SELECT id, name, target, host_key_alias, remote_hub_id, dedupe_key, os, created_at,
                    trusted_build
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
                trusted_build: r.get(8)?,
            })
        })?;
        rows.collect()
    })
    .await
}

pub(crate) async fn load_followed(db: &Db) -> Result<Vec<MachineId>, String> {
    db.call(|conn| {
        let mut stmt = conn.prepare("SELECT machine_id FROM machine_updates")?;
        stmt.query_map([], |r| r.get(0))?.collect()
    })
    .await
}

impl Machines {
    pub(crate) fn new(rows: Vec<MachineRow>, setup: Setup) -> Machines {
        let entry_of = |row: MachineRow| Entry {
            update_lost: setup.followed.contains(&row.id),
            ..Entry::new(row)
        };
        let entries = rows.into_iter().map(|row| (row.id.clone(), entry_of(row)));
        let table = Table {
            entries: entries.collect(),
            ..Table::default()
        };
        Machines {
            inner: Arc::new(Inner {
                table: Mutex::new(table),
                remote: setup.remote,
                ssh: setup.ssh,
                http: setup.http,
                launches: Launches::new(setup.db.clone(), setup.log.clone(), setup.publish.clone()),
                db: setup.db,
                log: setup.log,
                publish: setup.publish,
                start_wait: setup.start_wait,
                data_links: setup.data_links,
                releases: setup.releases,
                first_tries: Mutex::default(),
                changes: watch::Sender::default(),
                clock: setup.clock,
                update_ended: setup.update_ended,
            }),
        }
    }

    pub(crate) fn ssh(&self) -> &Ssh {
        &self.inner.ssh
    }

    pub(crate) fn publish(&self, kind: &str, data: Value) {
        (self.inner.publish)(kind, data);
    }

    pub(crate) fn http(&self) -> &HttpClient {
        &self.inner.http
    }

    pub(crate) fn launches(&self) -> &Launches {
        &self.inner.launches
    }

    pub async fn own_sessions(&self, id: &MachineId) -> HashMap<String, String> {
        self.launches().labels_of_sessions(id).await
    }

    pub fn list(&self) -> Vec<MachineView> {
        let table = self.inner.table();
        table.in_order().into_iter().map(Entry::view).collect()
    }

    pub(crate) fn changes(&self) -> watch::Receiver<()> {
        self.inner.changes.subscribe()
    }

    pub(crate) fn one_that_installs(&self) -> Option<MachineId> {
        let table = self.inner.table();
        let mut entries = table.in_order().into_iter();
        let entry = entries.find(|entry| entry.is_installing())?;
        Some(entry.row.id.clone())
    }

    pub fn get(&self, id: &MachineId) -> Option<MachineView> {
        self.inner.table().entries.get(id).map(Entry::view)
    }

    pub fn row(&self, id: &MachineId) -> Option<MachineRow> {
        self.inner.table().entries.get(id).map(|e| e.row.clone())
    }

    pub(crate) fn connect_all(&self) {
        let ids: Vec<MachineId> = self.inner.table().entries.keys().cloned().collect();
        for id in ids {
            let over = CancellationToken::new();
            self.first_tries().insert(id.clone(), over.clone());
            let machines = self.clone();
            tokio::spawn(async move {
                let _over = over.drop_guard();
                machines.connect(&id).await;
            });
        }
    }

    fn first_tries(&self) -> MutexGuard<'_, HashMap<MachineId, CancellationToken>> {
        self.inner
            .first_tries
            .lock()
            .unwrap_or_else(|p| p.into_inner())
    }

    pub async fn first_try_over(&self, id: &MachineId) {
        let over = self.first_tries().get(id).cloned();
        if let Some(over) = over {
            over.cancelled().await;
        }
    }

    pub async fn connect(&self, id: &MachineId) {
        let Some((row, generation)) = self.begin(id) else {
            return;
        };
        let (machines, id) = (self.clone(), id.clone());
        let steps = async move { machines.steps(&id, row, generation).await };
        let _ = tokio::spawn(steps).await;
    }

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

    fn begin(&self, id: &MachineId) -> Option<(MachineRow, u64)> {
        let mut table = self.inner.table();
        let generation = table.next_generation();
        match table.entries.get_mut(id) {
            Some(entry) if entry.state == MachineState::Offline => {
                entry.generation = generation;
                entry.state = MachineState::Connecting;
                entry.reason = None;
                entry.held_build = None;
                entry.warnings.clear();
                self.inner.emit(entry);
                Some((entry.row.clone(), generation))
            }
            _ => None,
        }
    }

    fn fail(&self, id: &MachineId, generation: u64, e: OpenError) {
        let (reason, held, detail) = match e {
            OpenError::Offline { reason, detail } | OpenError::NotChecked { reason, detail } => {
                (reason, None, detail)
            }
            OpenError::Unofficial { build, detail, .. } => {
                (Reason::Unofficial, Some(build), detail)
            }
            OpenError::Abandoned => return,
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
            entry.held_build = held;
            self.inner.emit(entry);
        }
    }

    async fn steps(&self, id: &MachineId, row: MachineRow, generation: u64) {
        let inner = Arc::clone(&self.inner);
        let wanted_id = id.clone();
        let wanted = move || inner.is_current(&wanted_id, generation);
        let opened = match pinned_of(&row) {
            Ok(p) => self.open_while(&p, &row, &wanted).await,
            Err(e) => Err(ssh_failed(e)),
        };
        match opened {
            Ok(opened) => self.attach_as(id, opened, Some(generation)).await,
            Err(e) => self.fail(id, generation, e),
        }
    }

    pub async fn disconnect(&self, id: &MachineId, reason: Reason) {
        self.take_offline(id, reason, None).await;
    }

    pub(crate) async fn hold(&self, id: &MachineId, build: String) {
        self.take_offline(id, Reason::Unofficial, Some(build)).await;
    }

    async fn take_offline(&self, id: &MachineId, reason: Reason, held: Option<String>) {
        let link = {
            let mut table = self.inner.table();
            let generation = table.next_generation();
            let Some(entry) = table.entries.get_mut(id) else {
                return;
            };
            entry.generation = generation;
            let changed = entry.state != MachineState::Offline
                || entry.reason != Some(reason)
                || entry.held_build != held;
            let link = entry.go_offline(reason);
            entry.held_build = held;
            if changed {
                self.inner.emit(entry);
            }
            link
        };
        if let Some(link) = link {
            link.end().await;
        }
    }

    /// A remote core stopped on the remote leaves the forward up.
    pub(crate) async fn check_answers(&self, id: &MachineId) -> bool {
        let found = {
            let table = self.inner.table();
            table.entries.get(id).and_then(|e| match &e.link {
                Some(link) if e.state == MachineState::Connected && !e.is_followed() => {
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
                hub_base::auth::STATE_PATH,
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
                || entry.is_followed()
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

    pub fn insert(&self, row: MachineRow) {
        let mut table = self.inner.table();
        match table.entries.get_mut(&row.id) {
            Some(entry) => entry.row = row,
            None => {
                table.entries.insert(row.id.clone(), Entry::new(row));
            }
        }
    }

    pub fn remove(&self, id: &MachineId) {
        let removed = self.inner.table().entries.remove(id);
        self.inner.changes.send_replace(());
        if let Some(Entry {
            link: Some(link), ..
        }) = removed
        {
            link.stop();
        }
    }

    pub fn rename(&self, id: &MachineId, name: &str) {
        if let Some(entry) = self.inner.table().entries.get_mut(id) {
            entry.row.name = name.to_string();
        }
    }

    pub(crate) fn set_host_key_alias(&self, id: &MachineId, alias: &str) {
        if let Some(entry) = self.inner.table().entries.get_mut(id) {
            entry.row.host_key_alias = alias.to_string();
        }
    }

    pub(crate) fn set_trusted_build(&self, id: &MachineId, build: &str) {
        if let Some(entry) = self.inner.table().entries.get_mut(id) {
            entry.row.trusted_build = Some(build.to_string());
        }
    }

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

    pub(crate) async fn open(&self, p: &Pinned, os: &str) -> Result<Opened, OpenError> {
        let row = MachineRow {
            id: String::new(),
            name: p.target.host.clone(),
            target: String::new(),
            host_key_alias: p.alias.clone(),
            remote_hub_id: None,
            dedupe_key: String::new(),
            os: os.to_string(),
            created_at: 0,
            trusted_build: None,
        };
        self.open_while(p, &row, &|| true).await
    }

    pub(crate) async fn attach(&self, id: &MachineId, opened: Opened) {
        self.attach_as(id, opened, None).await;
    }

    async fn open_while(
        &self,
        p: &Pinned,
        row: &MachineRow,
        wanted: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<Opened, OpenError> {
        let kind = RemoteKind::of(&row.os);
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
        let through = match self.through(p, row, port, local_port, wanted).await {
            Ok(through) => through,
            Err(e) => {
                forward.close().await;
                return Err(e);
            }
        };
        let data = if self.inner.data_links {
            self.open_data(p, kind, port, &row.name).await
        } else {
            None
        };
        if !wanted() {
            close_both(forward, data).await;
            return Err(OpenError::Abandoned);
        }
        Ok(Opened {
            forward,
            data,
            token: through.token,
            remote_port: port,
            hub_id: through.status.hub_id,
            bound_to_session: through.status.bound_to_session,
            linger: through.status.linger,
            api: through.api,
            version: through.version,
            features: through.features,
            warnings: through.warnings,
        })
    }

    async fn open_data(
        &self,
        p: &Pinned,
        kind: RemoteKind,
        port: u16,
        name: &str,
    ) -> Option<Box<dyn Forward>> {
        match self.inner.remote.forward(p, port, &kind.data_hold()).await {
            Ok(data) => Some(data),
            Err(e) => {
                self.inner.log.info(&format!(
                    "Couldn't open the data link of machine {name}: {e}"
                ));
                None
            }
        }
    }

    async fn through(
        &self,
        p: &Pinned,
        row: &MachineRow,
        remote_port: u16,
        local_port: u16,
        wanted: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<Through, OpenError> {
        let remote = &self.inner.remote;
        let kind = RemoteKind::of(&row.os);
        let host = format!("127.0.0.1:{remote_port}");
        // The local end answers as soon as ssh listens, whether the remote core runs or not.
        let deadline = tokio::time::Instant::now() + self.inner.start_wait;
        loop {
            let answer = remote
                .get(
                    local_port,
                    &host,
                    hub_base::auth::STATE_PATH,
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
        let checked = self
            .check_build(p, kind, remote_port, &version, row.trusted_build.as_deref())
            .await?;
        still(wanted)?;
        let unsure = match checked {
            (rules::Build::Official, _) => None,
            (rules::Build::Trusted, _) => Some("unofficial"),
            (rules::Build::Unchecked, _) => Some("unchecked"),
            (rules::Build::Unofficial, build) => {
                return Err(OpenError::Unofficial {
                    detail: format!("its program ({build}) is not the official {version}"),
                    build,
                    hub_id: status.hub_id,
                });
            }
        };
        let user = if status.linger == Some(false) {
            let user = remote.login_user(&p.target).await.unwrap_or_default();
            still(wanted)?;
            user
        } else {
            String::new()
        };
        let mut warnings = rules::warnings(status.linger, status.bound_to_session, &user);
        warnings.extend(unsure.map(|kind| json!({ "kind": kind })));
        Ok(Through {
            warnings,
            status,
            token,
            api,
            version,
            features,
        })
    }

    async fn check_build(
        &self,
        p: &Pinned,
        kind: RemoteKind,
        port: u16,
        version: &str,
        trusted: Option<&str>,
    ) -> Result<(rules::Build, String), OpenError> {
        let nothing = (rules::Build::Official, String::new());
        let Some(releases) = self.inner.releases.clone() else {
            return Ok(nothing);
        };
        let asked = version.to_string();
        let asking = tokio::task::spawn_blocking(move || releases.release(&asked));
        let release = match tokio::time::timeout(RELEASE_TIMEOUT, asking).await {
            Ok(Ok(release)) => release,
            Ok(Err(e)) => Release::Unavailable(e.to_string()),
            Err(_) => Release::Unavailable("no answer in time".to_string()),
        };
        if release == Release::Off {
            return Ok(nothing);
        }
        if let Release::NotReleased(why) | Release::Unavailable(why) = &release {
            self.inner
                .log
                .info(&format!("No checksums of the official {version}: {why}"));
        }
        let build = match self.inner.remote.exec(p, &kind.running_build(port)).await {
            Ok(out) => rules::build_of(&out.stdout),
            Err(SshError::Remote { .. }) => rules::UNKNOWN_BUILD.to_string(),
            Err(e) => {
                return Err(OpenError::NotChecked {
                    reason: rules::reason_of(&e),
                    detail: e.to_string(),
                });
            }
        };
        Ok((rules::judge(&build, &release, trusted), build))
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
            Err(e) => {
                self.inner.log.error(&format!(
                    "Couldn't record the new hub id of machine {}: {e}",
                    row.name
                ));
                None
            }
        }
    }

    pub(crate) fn reread_after_restart(&self, id: &MachineId) {
        let machines = self.clone();
        let id = id.clone();
        tokio::spawn(async move { machines.reread_remote(&id).await });
    }

    async fn reread_remote(&self, id: &MachineId) {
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
            Err(OpenError::Unofficial { build, detail, .. }) => {
                self.inner.log.info(&format!(
                    "Machine {} goes offline after its core restarted: {detail}",
                    reach.row.name
                ));
                if self.inner.latest_reread(id, generation, ticket) {
                    self.hold(id, build).await;
                }
                return;
            }
            Err(e @ (OpenError::Offline { .. } | OpenError::NotChecked { .. })) => {
                if let OpenError::NotChecked { .. } = &e {
                    self.warn_unchecked(id, generation, ticket);
                }
                if let OpenError::Offline { detail, .. } | OpenError::NotChecked { detail, .. } = e
                {
                    self.inner.log.info(&format!(
                        "Couldn't read machine {} again after its core restarted: {detail}",
                        reach.row.name
                    ));
                }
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

    fn warn_unchecked(&self, id: &MachineId, generation: u64, ticket: u64) {
        let unchecked = json!({ "kind": "unchecked" });
        let mut table = self.inner.table();
        if let Some(entry) = table.entries.get_mut(id)
            && Inner::not_updating_entry(entry, generation)
            && entry.rereads == ticket
            && !entry.warnings.contains(&unchecked)
        {
            entry.warnings.push(unchecked);
            self.inner.emit(entry);
        }
    }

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
        let serial = table.next_data_serial();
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
            data,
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
        entry.forget_running_update();
        #[cfg(feature = "test-hooks")]
        {
            entry.for_test = false;
        }
        let data = data.map(|data| watch_data(&self.inner, id, attach_generation, serial, data));
        entry.link = Some(Link {
            base,
            host: format!("127.0.0.1:{remote_port}"),
            token,
            local_port,
            remote_port,
            stop,
            watcher,
            data,
        });
        self.inner.emit(entry);
        None
    }
}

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
