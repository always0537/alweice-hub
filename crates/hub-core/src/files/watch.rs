//! Watching the paths the web app shows (PRD-37 I16, ADR-37-1, ADR-37-6): which folder the
//! system watches for each path, the leases that ask for them, which watched paths an event is
//! about, and the debounce before `files.changed` goes out.
//!
//! What the system watches (a "unit") differs by platform. Linux: the folder itself, or the
//! parent folder of a file or a missing path, never recursive. Windows: the first folder below
//! the drive root, recursive (or the root alone, not recursive), because a folder watched with
//! `ReadDirectoryChangesW` cannot have any of its parents renamed; the root is the only parent
//! of a first-level folder.
//!
//! `notify` hands its events over on a thread of its own; they reach the async task here
//! through a channel, never by locking the watches from that thread.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, SystemTime};

use axum::Extension;
use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::extract::rejection::BytesRejection;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use hub_platform::{HostOs, dir_key};
use notify::event::ModifyKind;
use notify::{Event, EventKind, RecursiveMode};
use serde_json::{Value, json};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::time::Instant;

use crate::auth::Auth;
use crate::body::object;
use crate::clock::Clock;
use crate::error::ApiError;
use crate::log::Log;
use crate::server::AppState;
use crate::sessions::Sessions;

pub(crate) const WATCH_PATH: &str = "/api/files/watch";

/// The most paths one lease may ask for.
const MAX_PATHS: usize = 500;
/// How often leases not renewed in time are looked for.
pub(crate) const WATCH_SWEEP_EVERY: Duration = Duration::from_secs(5);

/// How long a lease lives without being renewed.
pub(crate) const LEASE_SECS: i64 = 60;
/// How long the changes must stay quiet before `files.changed` goes out.
pub(crate) const QUIET: Duration = Duration::from_millis(200);
/// The longest a change waits from the first one in its batch, so a file written without pause
/// still gets its event.
pub(crate) const LONGEST_WAIT: Duration = Duration::from_secs(1);

/// Which rule picks the unit of a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rule {
    Linux,
    Windows,
}

impl Rule {
    pub(crate) fn of_host() -> Rule {
        match hub_platform::host_os() {
            HostOs::Windows => Rule::Windows,
            HostOs::Linux => Rule::Linux,
        }
    }
}

/// A folder the system watches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Unit {
    pub path: PathBuf,
    pub recursive: bool,
}

/// One asked-for path and what the file system said about it when it was looked at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Plan {
    /// The normalized path: what `watching`, `fallback` and `files.changed` say.
    pub shown: String,
    /// What event paths are compared with: `shown` on Linux; on Windows with links resolved.
    pub matched: PathBuf,
    pub is_dir: bool,
    /// `None` when nothing can be watched for it (it goes to `fallback`).
    pub unit: Option<Unit>,
    /// When the unit's folder was created, if the file system says. A watched folder renamed
    /// away sends no event on Windows (nor on Linux when a parent of it is renamed): the watch
    /// follows it. A new folder at the same path is told apart by this.
    pub unit_born: Option<SystemTime>,
}

/// The unit that covers `matched`. `dir_exists` is asked about the folders it may pick.
pub(crate) fn unit_for(
    rule: Rule,
    matched: &Path,
    is_dir: bool,
    dir_exists: impl Fn(&Path) -> bool,
) -> Option<Unit> {
    match rule {
        Rule::Linux => {
            if is_dir {
                return Some(Unit {
                    path: matched.to_path_buf(),
                    recursive: false,
                });
            }
            let parent = matched.parent()?;
            dir_exists(parent).then(|| Unit {
                path: parent.to_path_buf(),
                recursive: false,
            })
        }
        Rule::Windows => {
            let mut root = PathBuf::new();
            let mut first = None;
            for part in matched.components() {
                match part {
                    Component::Prefix(_) | Component::RootDir => root.push(part),
                    Component::Normal(name) => {
                        first = Some(name);
                        break;
                    }
                    _ => return None,
                }
            }
            if root.as_os_str().is_empty() {
                return None;
            }
            match first.map(|name| root.join(name)) {
                Some(top) if dir_exists(&top) => Some(Unit {
                    path: top,
                    recursive: true,
                }),
                _ => Some(Unit {
                    path: root,
                    recursive: false,
                }),
            }
        }
    }
}

/// `normalized` with junctions and links resolved: its deepest part that exists, canonicalized
/// and normalized again (`\\?\C:\…` back to `C:\…`), with the missing rest put back.
pub(crate) fn resolved(
    normalized: &Path,
    canonicalize: impl Fn(&Path) -> io::Result<PathBuf>,
) -> PathBuf {
    let mut missing = Vec::new();
    let mut at = normalized;
    loop {
        if let Ok(real) = canonicalize(at) {
            let real =
                hub_platform::normalize_dir(&real.to_string_lossy(), Path::new("")).unwrap_or(real);
            return missing
                .iter()
                .rev()
                .fold(real, |path, name| path.join(name));
        }
        match (at.parent(), at.file_name()) {
            (Some(parent), Some(name)) => {
                missing.push(name.to_os_string());
                at = parent;
            }
            _ => return normalized.to_path_buf(),
        }
    }
}

/// Looks `normalized` up on disk and plans its watch. Blocking: run it off the async threads.
pub(crate) fn plan(rule: Rule, normalized: &Path) -> Plan {
    let is_dir = |p: &Path| fs::metadata(p).is_ok_and(|m| m.is_dir());
    let matched = match rule {
        Rule::Linux => normalized.to_path_buf(),
        Rule::Windows => resolved(normalized, |p| fs::canonicalize(p)),
    };
    let dir = is_dir(&matched);
    let unit = unit_for(rule, &matched, dir, is_dir);
    let unit_born = unit
        .as_ref()
        .and_then(|u| fs::metadata(&u.path).and_then(|m| m.created()).ok());
    Plan {
        shown: normalized.to_string_lossy().into_owned(),
        unit,
        unit_born,
        matched,
        is_dir: dir,
    }
}

/// Adding and removing the system's watches: `notify`'s watcher, or a fake in the tests.
pub(crate) trait Backend: Send {
    fn watch(&mut self, unit: &Unit) -> notify::Result<()>;
    fn unwatch(&mut self, path: &Path) -> notify::Result<()>;
}

impl<W: notify::Watcher + Send> Backend for W {
    fn watch(&mut self, unit: &Unit) -> notify::Result<()> {
        let mode = if unit.recursive {
            RecursiveMode::Recursive
        } else {
            RecursiveMode::NonRecursive
        };
        notify::Watcher::watch(self, &unit.path, mode)
    }

    fn unwatch(&mut self, path: &Path) -> notify::Result<()> {
        notify::Watcher::unwatch(self, path)
    }
}

/// The backend when the system's watcher could not be made: every path goes to `fallback`.
pub(crate) struct Unavailable;

impl Backend for Unavailable {
    fn watch(&mut self, _: &Unit) -> notify::Result<()> {
        Err(notify::Error::generic("no file watcher"))
    }

    fn unwatch(&mut self, _: &Path) -> notify::Result<()> {
        Ok(())
    }
}

struct Lease {
    plans: Vec<Plan>,
    expires: i64,
}

/// A watched path an event path may be about.
struct Hit {
    shown: String,
    is_dir: bool,
}

/// What a subscription answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Subscribed {
    pub lease: String,
    pub watching: Vec<String>,
    pub fallback: Vec<String>,
}

/// What one event from the watcher means.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Seen {
    /// The watched paths it changed, in `watching`'s spelling.
    pub changed: Vec<String>,
    /// A unit itself moved: every path must be planned again (see [`Watches::replan`]).
    pub replan: bool,
}

/// The leases and the units they keep watched.
pub(crate) struct Watches {
    rule: Rule,
    backend: Box<dyn Backend>,
    log: Option<Log>,
    leases: HashMap<String, Lease>,
    /// Every watched unit by the `dir_key` of its path, with how many plans use it and when its
    /// folder was created.
    units: HashMap<String, (Unit, usize, Option<SystemTime>)>,
    /// Units whose folder was renamed or removed: the system no longer watches them, so they
    /// are watched again when still wanted.
    dead: HashSet<String>,
    /// The watched plans by the `dir_key` of their `matched` path.
    index: HashMap<String, Vec<Hit>>,
}

fn key(path: &Path) -> String {
    dir_key(path)
}

/// The key of a path an event names, spelled as the plans are.
fn event_key(path: &Path) -> String {
    match hub_platform::normalize_dir(&path.to_string_lossy(), Path::new("")) {
        Ok(normalized) => key(&normalized),
        Err(_) => key(path),
    }
}

impl Watches {
    pub(crate) fn new(rule: Rule, backend: Box<dyn Backend>, log: Option<Log>) -> Watches {
        Watches {
            rule,
            backend,
            log,
            leases: HashMap::new(),
            units: HashMap::new(),
            dead: HashSet::new(),
            index: HashMap::new(),
        }
    }

    pub(crate) fn rule(&self) -> Rule {
        self.rule
    }

    /// How many units the system watches now.
    pub(crate) fn watched_dirs(&self) -> usize {
        self.units.len()
    }

    /// Replaces the plans of `lease` (a new one when it is unknown or has expired), renewing it
    /// until `now` + [`LEASE_SECS`].
    pub(crate) fn subscribe(
        &mut self,
        lease: Option<&str>,
        plans: Vec<Plan>,
        now: i64,
    ) -> Subscribed {
        let id = match lease {
            Some(id) if self.leases.get(id).is_some_and(|l| l.expires > now) => id.to_string(),
            _ => crate::ids::new_hex_id(),
        };
        if let Some(stale) = lease.filter(|old| *old != id) {
            self.leases.remove(stale);
        }
        let mut seen = HashSet::new();
        let plans: Vec<Plan> = plans
            .into_iter()
            .filter(|p| seen.insert(key(Path::new(&p.shown))))
            .collect();
        self.leases.insert(
            id.clone(),
            Lease {
                plans,
                expires: now + LEASE_SECS,
            },
        );
        self.sync();
        let (watching, fallback) = self.leases[&id]
            .plans
            .iter()
            .map(|p| (p.unit.is_some(), p.shown.clone()))
            .partition::<Vec<_>, _>(|(watched, _)| *watched);
        Subscribed {
            lease: id,
            watching: watching.into_iter().map(|(_, s)| s).collect(),
            fallback: fallback.into_iter().map(|(_, s)| s).collect(),
        }
    }

    /// Drops the leases not renewed in time, and the units only they used.
    pub(crate) fn expire(&mut self, now: i64) {
        let before = self.leases.len();
        self.leases.retain(|_, l| l.expires > now);
        if self.leases.len() != before {
            self.sync();
        }
    }

    /// Every path that is planned now, once each, to be planned again.
    pub(crate) fn planned_paths(&self) -> Vec<PathBuf> {
        let mut seen = HashSet::new();
        self.leases
            .values()
            .flat_map(|l| &l.plans)
            .filter(|p| seen.insert(key(Path::new(&p.shown))))
            .map(|p| PathBuf::from(&p.shown))
            .collect()
    }

    /// Takes new plans for the paths they are about, in every lease.
    pub(crate) fn replan(&mut self, plans: Vec<Plan>) {
        let by_path: HashMap<String, Plan> = plans
            .into_iter()
            .map(|p| (key(Path::new(&p.shown)), p))
            .collect();
        for lease in self.leases.values_mut() {
            for plan in &mut lease.plans {
                if let Some(new) = by_path.get(&key(Path::new(&plan.shown))) {
                    *plan = Plan {
                        shown: plan.shown.clone(),
                        ..new.clone()
                    };
                }
            }
        }
        self.sync();
    }

    /// What an event from the watcher changed. An error or a lost batch of events (`notify`'s
    /// rescan flag) changes every watched path, as anything may have happened.
    pub(crate) fn on_event(&mut self, event: notify::Result<Event>) -> Seen {
        let event = match event {
            Ok(event) if !event.need_rescan() => event,
            _ => {
                return Seen {
                    changed: self.watched_paths(),
                    replan: false,
                };
            }
        };
        let mut changed = Vec::new();
        let mut seen = HashSet::new();
        for path in &event.paths {
            let own = self.index.get(&event_key(path)).into_iter().flatten();
            let parent = path
                .parent()
                .and_then(|parent| self.index.get(&event_key(parent)))
                .into_iter()
                .flatten()
                .filter(|hit| hit.is_dir);
            for hit in own.chain(parent) {
                if seen.insert(hit.shown.as_str()) {
                    changed.push(hit.shown.clone());
                }
            }
        }
        let replan = self.unit_moved(&event);
        Seen { changed, replan }
    }

    /// Whether `event` renames or removes a watched folder itself, or (Windows) brings a new
    /// name into a drive root watched alone, which may be a first-level folder a plan needs.
    fn unit_moved(&mut self, event: &Event) -> bool {
        let renamed = matches!(event.kind, EventKind::Modify(ModifyKind::Name(_)));
        let removed = renamed || matches!(event.kind, EventKind::Remove(_));
        let added = renamed || matches!(event.kind, EventKind::Create(_));
        let mut moved = false;
        for path in &event.paths {
            let own = event_key(path);
            if removed && self.units.contains_key(&own) {
                self.dead.insert(own);
                moved = true;
            }
            if added
                && self.rule == Rule::Windows
                && path.parent().is_some_and(|parent| {
                    self.units
                        .get(&event_key(parent))
                        .is_some_and(|(unit, _, _)| !unit.recursive)
                })
            {
                moved = true;
            }
        }
        moved
    }

    /// Every watched path, once each.
    fn watched_paths(&self) -> Vec<String> {
        let mut seen = HashSet::new();
        self.index
            .values()
            .flatten()
            .filter(|hit| seen.insert(hit.shown.as_str()))
            .map(|hit| hit.shown.clone())
            .collect()
    }

    /// Makes the system's watches match the plans: a unit no plan uses any more is unwatched, a
    /// new one watched. A plan whose unit cannot be watched loses it (it goes to `fallback`
    /// until its lease plans it again).
    fn sync(&mut self) {
        let mut want: HashMap<String, (Unit, usize, Option<SystemTime>)> = HashMap::new();
        for plan in self.leases.values().flat_map(|l| &l.plans) {
            if let Some(unit) = &plan.unit {
                let entry = want
                    .entry(key(&unit.path))
                    .or_insert_with(|| (unit.clone(), 0, None));
                entry.1 += 1;
                entry.2 = entry.2.max(plan.unit_born);
            }
        }
        let unused: Vec<String> = self
            .units
            .keys()
            .filter(|k| !want.contains_key(*k))
            .cloned()
            .collect();
        for k in unused {
            if let Some((unit, _, _)) = self.units.remove(&k) {
                self.unwatch(&unit.path);
            }
        }
        let mut failed = HashSet::new();
        for (k, (unit, count, born)) in want {
            // A folder created after the watched one stands at its path now: watch it anew. A
            // plan made before the last watch may still carry an older time; that is no reason.
            let had = self
                .units
                .get(&k)
                .filter(|(have, _, have_born)| *have == unit && born <= *have_born)
                .map(|(_, _, have_born)| *have_born);
            let live = !self.dead.contains(&k) && had.is_some();
            if live || self.backend.watch(&unit).is_ok() {
                let born = if live { had.flatten() } else { born };
                self.units.insert(k, (unit, count, born));
            } else {
                self.units.remove(&k);
                failed.insert(k);
            }
        }
        self.dead.clear();
        self.index.clear();
        for plan in self.leases.values_mut().flat_map(|l| &mut l.plans) {
            if plan
                .unit
                .as_ref()
                .is_some_and(|unit| failed.contains(&key(&unit.path)))
            {
                plan.unit = None;
            }
            if plan.unit.is_some() {
                self.index.entry(key(&plan.matched)).or_default().push(Hit {
                    shown: plan.shown.clone(),
                    is_dir: plan.is_dir,
                });
            }
        }
    }

    /// A folder already gone was unwatched by the system: `notify` says `WatchNotFound`, which
    /// is not worth a word.
    fn unwatch(&mut self, path: &Path) {
        match self.backend.unwatch(path) {
            Ok(()) => {}
            Err(e) if matches!(e.kind, notify::ErrorKind::WatchNotFound) => {}
            Err(e) => {
                if let Some(log) = &self.log {
                    log.error(&format!("stop watching {}: {e}", path.display()));
                }
            }
        }
    }
}

/// The changed paths gathered until they go out: [`QUIET`] after the last change, or
/// [`LONGEST_WAIT`] after the first.
#[derive(Default)]
pub(crate) struct Debounce {
    paths: Vec<String>,
    seen: HashSet<String>,
    first: Option<Instant>,
    last: Option<Instant>,
}

impl Debounce {
    pub(crate) fn add(&mut self, paths: Vec<String>, now: Instant) {
        if paths.is_empty() {
            return;
        }
        for path in paths {
            if self.seen.insert(path.clone()) {
                self.paths.push(path);
            }
        }
        self.first.get_or_insert(now);
        self.last = Some(now);
    }

    /// When the gathered paths go out; `None` while there are none.
    pub(crate) fn due(&self) -> Option<Instant> {
        Some((self.last? + QUIET).min(self.first? + LONGEST_WAIT))
    }

    /// The gathered paths, when they are due at `now`.
    pub(crate) fn take(&mut self, now: Instant) -> Option<Vec<String>> {
        if self.due()? > now {
            return None;
        }
        let taken = std::mem::take(self);
        Some(taken.paths)
    }
}

type Events = UnboundedReceiver<notify::Result<Event>>;

/// Windows names a file changed through a short 8.3 path (`C:\Users\RUNNER~1\…`) by that
/// short name, while plans hold long ones. Generated short names always hold a `~`: only those
/// paths are looked up. Runs on `notify`'s thread, which may block.
fn long_names(rule: Rule, mut event: Event) -> Event {
    if rule == Rule::Windows {
        for path in &mut event.paths {
            if path.to_string_lossy().contains('~') {
                *path = resolved(path, |p| fs::canonicalize(p));
            }
        }
    }
    event
}

/// This core's watches, with the events of its one watcher until [`start`] takes them.
pub(crate) struct FileWatch {
    rule: Rule,
    watches: Arc<Mutex<Watches>>,
    events: Mutex<Option<Events>>,
}

fn lock(watches: &Mutex<Watches>) -> MutexGuard<'_, Watches> {
    watches.lock().unwrap_or_else(|p| p.into_inner())
}

impl FileWatch {
    pub(crate) fn new(log: Log) -> FileWatch {
        let rule = Rule::of_host();
        let (tx, rx) = unbounded_channel();
        let backend: Box<dyn Backend> =
            match notify::recommended_watcher(move |event: notify::Result<Event>| {
                let _ = tx.send(event.map(|e| long_names(rule, e)));
            }) {
                Ok(watcher) => Box::new(watcher),
                Err(e) => {
                    log.error(&format!("cannot watch files: {e}"));
                    Box::new(Unavailable)
                }
            };
        FileWatch {
            rule,
            watches: Arc::new(Mutex::new(Watches::new(rule, backend, Some(log)))),
            events: Mutex::new(Some(rx)),
        }
    }

    /// How many units the system watches now.
    #[cfg(feature = "test-hooks")]
    pub(crate) fn watched_dirs(&self) -> usize {
        lock(&self.watches).watched_dirs()
    }
}

/// Starts the task that turns the watcher's events into `files.changed` on `bus` and lets
/// leases expire, every `sweep`, by `clock`. It ends when `closing` turns true.
pub(crate) fn start(
    watch: &FileWatch,
    bus: Weak<Sessions>,
    clock: Arc<dyn Clock>,
    sweep: Duration,
    closing: tokio::sync::watch::Receiver<bool>,
) {
    let Some(events) = watch
        .events
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .take()
    else {
        return;
    };
    tokio::spawn(run(
        watch.watches.clone(),
        events,
        bus,
        clock,
        sweep,
        closing,
    ));
}

async fn run(
    watches: Arc<Mutex<Watches>>,
    mut events: Events,
    bus: Weak<Sessions>,
    clock: Arc<dyn Clock>,
    sweep: Duration,
    mut closing: tokio::sync::watch::Receiver<bool>,
) {
    let mut debounce = Debounce::default();
    let mut sweeper = tokio::time::interval(sweep);
    sweeper.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        let due = debounce.due();
        // Only picks what happened: the work is done after, so no branch's future (the closing
        // one borrows a value that is not Send) is held across an await.
        let step = tokio::select! {
            _ = closing.wait_for(|closing| *closing) => Step::Stop,
            event = events.recv() => event.map_or(Step::Stop, Step::Event),
            _ = tokio::time::sleep_until(due.unwrap_or_else(Instant::now)), if due.is_some() => {
                Step::Due
            }
            _ = sweeper.tick() => Step::Sweep,
        };
        match step {
            Step::Stop => break,
            Step::Event(event) => {
                let seen = lock(&watches).on_event(event);
                debounce.add(seen.changed, Instant::now());
                if seen.replan {
                    replan_all(&watches).await;
                }
            }
            Step::Due => {
                if let Some(paths) = debounce.take(Instant::now())
                    && let Some(sessions) = bus.upgrade()
                {
                    sessions.publish("files.changed", None, json!({ "paths": paths }));
                }
            }
            Step::Sweep => {
                let now = clock.now();
                let watches = watches.clone();
                let _ = tokio::task::spawn_blocking(move || lock(&watches).expire(now)).await;
            }
        }
    }
}

enum Step {
    Stop,
    Event(notify::Result<Event>),
    Due,
    Sweep,
}

/// Plans every path again, off the async threads (it reads the disk).
async fn replan_all(watches: &Arc<Mutex<Watches>>) {
    let watches = watches.clone();
    let _ = tokio::task::spawn_blocking(move || {
        let (rule, paths) = {
            let w = lock(&watches);
            (w.rule(), w.planned_paths())
        };
        let plans = paths.iter().map(|path| plan(rule, path)).collect();
        lock(&watches).replan(plans);
    })
    .await;
}

/// The paths and the lease of a request body, or the 400 to send.
fn read_body(
    body: Result<Bytes, BytesRejection>,
) -> Result<(Vec<String>, Option<String>), ApiError> {
    let body = object(body)?;
    let paths = body
        .get("paths")
        .and_then(Value::as_array)
        .and_then(|list| {
            list.iter()
                .map(|p| p.as_str().map(str::to_string))
                .collect::<Option<Vec<_>>>()
        })
        .ok_or_else(|| ApiError::bad_request("\"paths\" must be a list of strings."))?;
    if paths.len() > MAX_PATHS {
        return Err(ApiError::bad_request(format!(
            "At most {MAX_PATHS} paths at once."
        )));
    }
    let lease = match body.get("lease") {
        None => None,
        Some(Value::String(lease)) => Some(lease.clone()),
        Some(_) => return Err(ApiError::bad_request("\"lease\" must be a string.")),
    };
    Ok((paths, lease))
}

/// `POST /api/files/watch` with `{"paths": [...], "lease": "<id>"}`: watches these paths for
/// this lease (instead of what it asked for before) and renews it.
pub(crate) async fn watch(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if let Err(e) = crate::auth::allow_browser(auth.as_deref(), &headers) {
        return e.into_response();
    }
    let (paths, lease) = match read_body(body) {
        Ok(read) => read,
        Err(e) => return e.into_response(),
    };
    let Some(home) = state.config.home.clone() else {
        return state
            .internal("watch files", hub_platform::NO_HOME_MESSAGE)
            .into_response();
    };
    let rule = state.files.watch.rule;
    let watches = state.files.watch.watches.clone();
    let now = state.config.clock.now();
    let answer = tokio::task::spawn_blocking(move || {
        // The web app sends absolute paths only: a relative one is left out, not refused.
        let plans: Vec<Plan> = paths
            .iter()
            .filter_map(|raw| super::normalize_path(raw, &home).ok())
            .map(|path| plan(rule, &path))
            .collect();
        lock(&watches).subscribe(lease.as_deref(), plans, now)
    })
    .await;
    match answer {
        Ok(answer) => Json(json!({
            "lease": answer.lease,
            "watching": answer.watching,
            "fallback": answer.fallback,
        }))
        .into_response(),
        Err(e) => state.internal("watch files", e).into_response(),
    }
}

#[cfg(test)]
mod tests;
