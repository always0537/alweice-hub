//! The jobs that change the marketplaces and the installed plugins (PRD-53): one at a time, in the order they were asked
//! for, each with a time limit. Two at once could change the same folder, or the same agent.
//!
//! The jobs are in memory only: after a restart what is true is what is on the disk and in the
//! agents. A failed one is kept for a while so that every open web page can say why.
//!
//! `plugins.changed` ([`EVENT`]) says only that something changed: the CLI's token hears it too, and
//! only a browser may read which plugins there are. `plugins.notice` does name plugins (ADR-67-1):
//! the core sends it for what [`super::notices`] has to tell.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::future::Future;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use hub_agent_base::plugins::PluginDriver;
use hub_agent_base::quota::mask;
use hub_agent_base::{AgentEnv, AgentKind, Kinds, registry};
use hub_base::Db;
use hub_base::clock::Clock;
use hub_base::error::ApiError;
use hub_base::log::Log;
use hub_base::store;
use hub_files::manage::place::children;
use hub_files::trash::remove_item;
use hub_folders::Folders;
pub(super) use hub_platform::patiently;
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::{OwnedRwLockReadGuard, OwnedRwLockWriteGuard, RwLock};
use tokio::task::JoinSet;
use tokio::time::Instant;

use super::address::Address;
use super::backups::Backups;
use super::folder::same_name;
use super::list::{Inspected, PackedIds};
use super::pending::Pending;
use super::project_place::Place;
use super::projects::ProjectPlugins;
use super::switch_folders::SwitchFolders;
use super::{
    auto, checks, errors, fill, installed, marketplaces, moves, package, pending, project_moves,
    project_sync, removals, updates,
};

/// How long one job may take, from when it starts to run.
pub(crate) const LIMIT: Duration = Duration::from_secs(5 * 60);

/// How long bringing one agent to what it is to become may take: an update has the same again for
/// each agent, on top of [`LIMIT`].
pub(crate) const SETTLE_LIMIT: Duration = Duration::from_secs(4 * 60);

pub(super) const TOO_LONG: &str = "This took too long.";

/// How often the agents are looked at for what is not as it is set, and the marketplaces for one
/// that is to be checked.
pub(crate) const SYNC: Duration = Duration::from_secs(60);

/// How long a failed job is kept.
pub(crate) const KEEP: Duration = Duration::from_secs(10 * 60);

/// Whether the marketplaces are checked every hour and the plugins updated, for those that are set to
/// it. Off until the Plugins page has the switches: nobody could turn it off before.
pub(crate) const AUTO_UPDATES: bool = false;

/// Sent at every change of a job, with `{"done":true}` when one ended, and when a marketplace
/// was removed or something was set to update itself or not, which are no jobs; also when a round
/// of checks starts and ends, and when why a plugin could not be updated by itself has changed.
pub(crate) const EVENT: &str = "plugins.changed";

/// Sends an event of a kind with its data. Must not block.
pub(crate) type Publish = Arc<dyn Fn(&str, Value) + Send + Sync>;

/// Gives a kind of agent (its id) the driver to use instead of its own.
type DriverOf = dyn Fn(&str) -> Arc<dyn PluginDriver> + Send + Sync;

/// [`DriverOf`], for tests.
#[derive(Clone)]
pub struct PluginDrivers(pub Arc<DriverOf>);

impl std::fmt::Debug for PluginDrivers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PluginDrivers")
    }
}

/// How the plugins of one kind of agent are managed.
#[derive(Clone)]
pub(super) enum Driver {
    OfKind(&'static dyn AgentKind),
    Given(Arc<dyn PluginDriver>),
}

impl Driver {
    pub fn get(&self) -> &dyn PluginDriver {
        match self {
            Driver::OfKind(kind) => kind.plugins(),
            Driver::Given(driver) => &**driver,
        }
    }
}

pub(crate) struct Settings {
    pub data_dir: PathBuf,
    /// `None` when the home folder is unknown.
    pub agent_env: Option<AgentEnv>,
    pub kinds: Kinds,
    /// `None` but in tests.
    pub drivers: Option<PluginDrivers>,
    pub db: Db,
    pub clock: Arc<dyn Clock>,
    pub log: Log,
    /// `None` when this machine has none.
    pub git: Option<PathBuf>,
    /// [`LIMIT`] but in tests.
    pub limit: Duration,
    /// [`SETTLE_LIMIT`] but in tests.
    pub settle_limit: Duration,
    /// [`SYNC`] but in tests.
    pub sync: Duration,
    /// [`KEEP`] but in tests.
    pub keep: Duration,
    /// [`AUTO_UPDATES`] but in tests.
    pub auto: bool,
    pub publish: Publish,
    /// See [`super::Deps::notices`].
    pub notices: UnboundedSender<Value>,
}

/// Why a request was turned away; no job was made.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    AlreadyAdded,
    NoGit,
    NotFound,
    /// A job of the marketplace, or of a plugin of it, is not finished.
    Busy,
    /// The plugins of the marketplace that are installed, by name.
    Installed(Vec<String>),
    AlreadyInstalled,
    /// The plugin is being removed.
    Removing,
    /// The plugin of this name that is installed is another marketplace's.
    SameName,
    CantInstall,
    NoUpdate,
    /// None of the agents has a copy of the user's own that can be moved.
    NothingToMove,
    NoAgents,
    /// The agent cannot be used, and what to do about it.
    Unavailable(String),
    /// The core is stopping.
    Stopping,
    /// For the log.
    Internal(String),
}

/// Why a job failed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Failure {
    pub code: &'static str,
    pub message: String,
    /// The agents it failed in; shown beside the error, not in it.
    #[serde(skip)]
    pub failures: Vec<AgentFailure>,
}

/// Why a job failed in one agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct AgentFailure {
    /// The agent's id.
    pub agent: String,
    #[serde(skip)]
    pub name: String,
    /// What its driver said, masked.
    pub message: String,
}

impl Failure {
    /// `message` may come from outside: it is masked here.
    pub(super) fn new(code: &'static str, message: &str) -> Failure {
        Failure {
            code,
            message: mask(message),
            failures: Vec::new(),
        }
    }

    /// `Ok` when there are none.
    pub(super) fn in_agents(failures: Vec<AgentFailure>) -> Result<(), Failure> {
        if failures.is_empty() {
            return Ok(());
        }
        let names: Vec<&str> = failures.iter().map(|f| f.name.as_str()).collect();
        Err(Failure {
            code: "AGENTS_FAILED",
            message: format!("Couldn't change {}", names.join(", ")),
            failures,
        })
    }

    fn timed_out() -> Failure {
        Failure::new("TIMED_OUT", TOO_LONG)
    }

    fn internal() -> Failure {
        Failure::new("INTERNAL", "Something went wrong; see logs/core.log.")
    }
}

/// A job can find out late what a request would have been refused for.
impl From<ApiError> for Failure {
    fn from(e: ApiError) -> Failure {
        Failure::new(e.code, &e.message)
    }
}

/// What a job does.
#[derive(Clone)]
pub(super) enum Task {
    Add(Address),
    /// Downloads the marketplace with this id again.
    Refresh(String),
    /// Installs a plugin in every agent that can take it.
    Install {
        /// Its marketplace's id.
        marketplace: String,
        plugin: String,
        /// Whether it is kept in another repository.
        is_far: bool,
    },
    /// Puts what the marketplace has now in the place of an installed plugin, in the store and in
    /// every agent.
    Update {
        marketplace: String,
        plugin: String,
        is_far: bool,
        /// Whether the Hub asked for it itself (PRD-67), and no user since.
        is_auto: bool,
    },
    /// Puts the Hub's plugin in the place of the user's own in some agents.
    Move {
        marketplace: String,
        plugin: String,
        /// Their ids, in order, each once.
        agents: Vec<String>,
        /// The key of the only project it is moved in, of one agent; `None` for what the agents
        /// have in the account.
        project: Option<String>,
        /// Whether it is kept in another repository and is not installed.
        is_far: bool,
    },
    /// Brings one agent to what the store has of an installed plugin.
    Settle {
        marketplace: String,
        plugin: String,
        agent: String,
        /// As of [`Task::Update`]. Such a one only tries again what failed, and no move.
        is_auto: bool,
    },
    /// Does what was left undone when the core stopped.
    GoOn,
    /// Brings the agents to what is set for them; with how that failed so far.
    Fill(Vec<AgentFailure>),
    /// Turns an installed plugin on or off in one agent.
    Switch {
        marketplace: String,
        plugin: String,
        /// The agent's id.
        agent: String,
        on: bool,
    },
    /// Removes an installed plugin from every agent and the store.
    Remove {
        marketplace: String,
        plugin: String,
    },
}

const DOWNLOADING: &str = "downloading";
const INSTALLING: &str = "installing";
const UPDATING: &str = "updating";
const MOVING: &str = "moving";

impl Task {
    fn kind(&self) -> &'static str {
        match self {
            Task::Add(_) => "add_marketplace",
            Task::Refresh(_) => "refresh",
            Task::Install { .. } => "install",
            Task::Update { .. } => "update",
            Task::Move { .. } => "move",
            Task::Settle { .. } | Task::GoOn | Task::Fill(_) => "settle",
            Task::Switch { on: true, .. } => "turn_on",
            Task::Switch { on: false, .. } => "turn_off",
            Task::Remove { .. } => "remove",
        }
    }

    /// Whether both are about the same: of two unfinished jobs of one kind, one is enough then.
    fn has_target_of(&self, other: &Task) -> bool {
        match (self, other) {
            (Task::Add(a), Task::Add(b)) => a.key == b.key,
            (Task::Refresh(a), Task::Refresh(b)) => a == b,
            (Task::Fill(_), Task::Fill(_)) => true,
            (Task::Install { .. }, Task::Install { .. })
            | (Task::Update { .. }, Task::Update { .. })
            | (Task::Remove { .. }, Task::Remove { .. }) => self.has_plugin_of(other),
            (Task::Move { agents: a, .. }, Task::Move { agents: b, .. }) => {
                a == b && self.project() == other.project() && self.has_plugin_of(other)
            }
            (Task::Switch { agent: a, .. }, Task::Switch { agent: b, .. })
            | (Task::Settle { agent: a, .. }, Task::Settle { agent: b, .. }) => {
                a == b && self.has_plugin_of(other)
            }
            _ => false,
        }
    }

    fn has_plugin_of(&self, other: &Task) -> bool {
        match (self.plugin(), other.plugin()) {
            (Some(a), Some(b)) => same_name(a, b) && self.marketplace() == other.marketplace(),
            _ => false,
        }
    }

    /// The id of the marketplace it is about.
    pub fn marketplace(&self) -> Option<&str> {
        match self {
            Task::Add(_) | Task::GoOn | Task::Fill(_) => None,
            Task::Refresh(id) => Some(id),
            Task::Install { marketplace, .. }
            | Task::Update { marketplace, .. }
            | Task::Move { marketplace, .. }
            | Task::Settle { marketplace, .. }
            | Task::Switch { marketplace, .. }
            | Task::Remove { marketplace, .. } => Some(marketplace),
        }
    }

    pub fn plugin(&self) -> Option<&str> {
        match self {
            Task::Add(_) | Task::Refresh(_) | Task::GoOn | Task::Fill(_) => None,
            Task::Install { plugin, .. }
            | Task::Update { plugin, .. }
            | Task::Move { plugin, .. }
            | Task::Settle { plugin, .. }
            | Task::Switch { plugin, .. }
            | Task::Remove { plugin, .. } => Some(plugin),
        }
    }

    /// The plugin that must not be on its way out when this begins.
    fn needs(&self) -> Option<&str> {
        match self {
            Task::Update { plugin, .. }
            | Task::Move { plugin, .. }
            | Task::Settle { plugin, .. }
            | Task::Switch { plugin, .. } => Some(plugin),
            Task::Add(_)
            | Task::Refresh(_)
            | Task::Install { .. }
            | Task::GoOn
            | Task::Fill(_)
            | Task::Remove { .. } => None,
        }
    }

    fn is_auto(&self) -> bool {
        matches!(
            self,
            Task::Update { is_auto: true, .. } | Task::Settle { is_auto: true, .. }
        )
    }

    /// A user asked for the same: it is done whatever is set for the plugin by then.
    fn becomes_the_users(&mut self) {
        if let Task::Update { is_auto, .. } | Task::Settle { is_auto, .. } = self {
            *is_auto = false;
        }
    }

    pub fn removes(&self, name: &str) -> bool {
        matches!(self, Task::Remove { plugin, .. } if same_name(plugin, name))
    }

    fn agent(&self) -> Option<&str> {
        match self {
            Task::Switch { agent, .. } | Task::Settle { agent, .. } => Some(agent),
            _ => None,
        }
    }

    fn project(&self) -> Option<&str> {
        match self {
            Task::Move { project, .. } => project.as_deref(),
            _ => None,
        }
    }

    /// Whether it can bring the plugin of `row` in the agent to what that is to become.
    pub fn settles(&self, row: &Pending) -> bool {
        match self {
            // Finishing a move removes the user's own copy, which the Hub does not do unasked.
            _ if self.is_auto() && row.own.is_some() => false,
            Task::GoOn => true,
            // What failed is not tried again by it.
            Task::Fill(_) => row.error.is_none(),
            Task::Update { plugin: of, .. }
            | Task::Move { plugin: of, .. }
            | Task::Settle { plugin: of, .. }
            | Task::Switch { plugin: of, .. }
            | Task::Remove { plugin: of, .. } => same_name(of, &row.plugin),
            Task::Add(_) | Task::Refresh(_) | Task::Install { .. } => false,
        }
    }

    /// What a job does first.
    fn first_step(&self) -> &'static str {
        match self {
            Task::Add(_)
            | Task::Refresh(_)
            | Task::Install { is_far: true, .. }
            | Task::Update { is_far: true, .. }
            | Task::Move { is_far: true, .. } => DOWNLOADING,
            Task::Install { .. } => INSTALLING,
            Task::Update { .. } | Task::Settle { .. } | Task::GoOn | Task::Fill(_) => UPDATING,
            Task::Move { .. } => MOVING,
            Task::Switch { .. } => "changing",
            Task::Remove { .. } => "removing",
        }
    }
}

enum State {
    Waiting,
    Running { step: &'static str },
    Failed { why: Failure, at: Instant },
}

struct Job {
    id: String,
    task: Task,
    state: State,
}

impl Job {
    fn view(&self) -> Value {
        let (state, step, error) = match &self.state {
            State::Waiting => ("waiting", None, None),
            State::Running { step } => ("running", Some(*step), None),
            State::Failed { why, .. } => ("failed", None, Some(why)),
        };
        let url = match &self.task {
            Task::Add(address) => Some(&address.url),
            _ => None,
        };
        json!({
            "id": self.id,
            "kind": self.task.kind(),
            "plugin": self.task.plugin(),
            "marketplace": self.task.marketplace(),
            "agent": self.task.agent(),
            "project": self.task.project(),
            "url": url,
            "state": state,
            "step": step,
            "error": error,
            "failures": error.map(|why| why.failures.as_slice()).unwrap_or_default(),
        })
    }

    /// Drops why it failed in the agent with the id `agent`; whether nothing else is left of it.
    fn forget_failure_in(&mut self, agent: &str) -> bool {
        let State::Failed { why, .. } = &mut self.state else {
            return false;
        };
        if self.task.agent() == Some(agent) {
            return true;
        }
        let mut rest = why.failures.clone();
        rest.retain(|failure| failure.agent != agent);
        if rest.len() == why.failures.len() {
            return false;
        }
        // Its message names the agents.
        match Failure::in_agents(rest) {
            Ok(()) => true,
            Err(left) => {
                *why = left;
                false
            }
        }
    }

    fn is_over(&self) -> bool {
        matches!(self.state, State::Failed { .. })
    }
}

#[derive(Default)]
pub(super) struct Held {
    /// In the order they were asked for; one that worked is gone.
    jobs: Vec<Job>,
    pub checks: checks::State,
    pub fill: fill::State,
    pub auto: auto::State,
    /// The tasks of the running job, the round of checks and the looks, and those not seen ending
    /// yet.
    pub tasks: JoinSet<()>,
    /// The ids of the marketplaces being removed: no job of theirs starts.
    removing: HashSet<String>,
    pub stopping: bool,
}

/// What goes on.
#[derive(Serialize)]
pub(crate) struct Progress {
    /// Every job not finished, and the ones that failed not long ago.
    jobs: Vec<Value>,
    /// Every marketplace being checked, and the ones that could not be.
    checks: Vec<Value>,
}

impl Held {
    fn drop_old(&mut self, keep: Duration) {
        self.jobs.retain(|job| match job.state {
            State::Failed { at, .. } => at.elapsed() < keep,
            State::Waiting | State::Running { .. } => true,
        });
    }

    /// The id of the unfinished job that is about to do the same as `task`. Only the last one
    /// about the same counts: on, off and on again are three jobs. One of the Hub's own that waits
    /// becomes the user's when `task` is; one that runs has begun as the Hub's. Either way the user
    /// has asked now, and what failed before is forgotten as for a new job.
    fn unfinished(&mut self, task: &Task) -> Option<String> {
        let is_same = |job: &&mut Job| job.task.has_target_of(task) && !job.is_over();
        let last = self.jobs.iter_mut().rfind(is_same)?;
        if last.task.kind() != task.kind() {
            return None;
        }
        let id = last.id.clone();
        if last.task.is_auto() && !task.is_auto() {
            if matches!(last.state, State::Waiting) {
                last.task.becomes_the_users();
            }
            self.forget_failures(task);
        }
        Some(id)
    }

    /// Whether the job `id` is one the Hub asked for itself.
    pub fn is_auto(&self, id: &str) -> bool {
        let mut jobs = self.jobs.iter();
        jobs.any(|job| job.id == id && job.task.is_auto())
    }

    /// Whether a job waits. Then [`Task::Fill`], which runs, goes on after those that do, with
    /// `failures`.
    pub fn fill_later(&mut self, failures: &[AgentFailure]) -> bool {
        let mut jobs = self.jobs.iter();
        let is_awaited = jobs.any(|job| matches!(job.state, State::Waiting));
        if is_awaited {
            // Not by `enqueue`: to that the one that runs is enough.
            self.jobs.push(Job {
                id: ulid::Ulid::new().to_string(),
                task: Task::Fill(failures.to_vec()),
                state: State::Waiting,
            });
        }
        is_awaited
    }

    /// What waits or runs.
    pub fn unfinished_tasks(&self) -> Vec<Task> {
        let unfinished = self.jobs.iter().filter(|job| !job.is_over());
        unfinished.map(|job| job.task.clone()).collect()
    }

    /// Drops what failed before `task`, which is about the same or about the same plugin. A switch
    /// is about one agent: why others failed stays, as they can be pressed one right after another.
    /// A job of the Hub's own leaves why a move failed: it does not try that again, and its user may
    /// not have seen it yet.
    pub fn forget_failures(&mut self, task: &Task) {
        if let Task::Switch { agent, .. } = task {
            self.jobs
                .retain_mut(|job| !job.task.has_plugin_of(task) || !job.forget_failure_in(agent));
            return;
        }
        self.jobs.retain(|job| {
            let is_kept = task.is_auto() && matches!(job.task, Task::Move { .. });
            let is_about_it = job.task.has_target_of(task) || job.task.has_plugin_of(task);
            is_kept || !job.is_over() || !is_about_it
        });
    }
}

#[derive(Clone)]
pub struct Plugins(pub(super) Arc<Inner>);

pub(super) struct Inner {
    pub settings: Settings,
    /// This Hub's, and what the agents know its store as.
    pub hub_id: String,
    pub market: String,
    held: Mutex<Held>,
    /// By the id of the marketplace.
    inspected: Mutex<HashMap<String, Inspected>>,
    packed_ids: Mutex<PackedIds>,
    /// Held by a job's work on files, in the blocking thread that does it: such work goes on
    /// when its job is dropped, and nothing else may start before it has ended.
    busy: Arc<tokio::sync::Mutex<()>>,
    /// Written while a folder of [`Inner::marketplaces`] or the store changes, read while one
    /// is read: Windows cannot move a folder someone reads in.
    shelf: Arc<RwLock<()>>,
    pub project_sync: project_sync::Syncing,
    /// Which projects there are; set right after the start, before any request.
    pub folders: OnceLock<Arc<Folders>>,
    /// See [`Inner::turn_of`].
    turns: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

impl Plugins {
    /// Cleans up what a core that stopped half way left, too, and starts the job that goes on with
    /// it in the agents: before anything uses the folders, or asks for another job.
    pub(crate) async fn start(settings: Settings) -> Result<Plugins, String> {
        let hub_id = settings.db.call(|c| store::hub_id(c)).await?;
        let hub_id = hub_id.ok_or("this Hub has no id")?;
        let plugins = Plugins(Arc::new(Inner {
            settings,
            market: market_name(&hub_id),
            hub_id,
            held: Mutex::default(),
            inspected: Mutex::default(),
            packed_ids: Mutex::default(),
            busy: Arc::default(),
            shelf: Arc::default(),
            project_sync: project_sync::Syncing::default(),
            folders: OnceLock::new(),
            turns: Mutex::default(),
        }));
        let inner = plugins.0.clone();
        let cleaned = tokio::task::spawn_blocking(move || inner.clean_up()).await;
        if let Err(e) = cleaned.map_err(|e| e.to_string()).flatten() {
            let log = &plugins.0.settings.log;
            log.error(&format!("Couldn't clean up the plugins' folders: {e}"));
        }
        match plugins.0.settings.db.call(|c| pending::all(c)).await {
            Ok(left) if left.is_empty() => {}
            // It is not waited for: the agents' CLIs can take minutes.
            Ok(_) => {
                let _ = plugins.enqueue(Task::GoOn);
            }
            Err(e) => {
                plugins.0.internal(e);
            }
        }
        if let Err(e) = removals::go_on(&plugins).await {
            plugins.0.internal(e);
        }
        plugins.fill();
        fill::keep_looking(&plugins.0, plugins.0.settings.sync);
        Ok(plugins)
    }

    /// Has the files of the projects brought to what is set for the agents there are now. Does not
    /// wait for it.
    pub fn sync_projects(&self) {
        self.0.project_sync.wake();
    }

    pub(crate) fn progress(&self) -> Progress {
        let mut held = self.0.lock();
        held.drop_old(self.0.settings.keep);
        Progress {
            jobs: held.jobs.iter().map(Job::view).collect(),
            checks: held.checks.view(),
        }
    }

    /// Starts adding the marketplace at `address`; the id of the job.
    pub(crate) async fn add(&self, address: Address) -> Result<String, Refused> {
        let key = address.key.clone();
        let there = self
            .0
            .settings
            .db
            .call(move |c| marketplaces::has_key(c, &key))
            .await
            .map_err(Refused::Internal)?;
        if there {
            return Err(Refused::AlreadyAdded);
        }
        if self.0.settings.git.is_none() {
            return Err(Refused::NoGit);
        }
        self.enqueue(Task::Add(address))
    }

    /// Starts downloading the marketplace `id` again; the id of the job.
    pub(crate) async fn refresh(&self, id: String) -> Result<String, Refused> {
        let row = id.clone();
        let db = &self.0.settings.db;
        let there = db.call(move |c| marketplaces::url(c, &row)).await;
        if there.map_err(Refused::Internal)?.is_none() {
            return Err(Refused::NotFound);
        }
        self.0.lock().checks.forget_errors(&id, None);
        self.enqueue(Task::Refresh(id))
    }

    /// Removes the marketplace `id` and what was downloaded of it. Goes on to its end when the
    /// future is dropped.
    pub(crate) async fn remove(&self, id: String) -> Result<(), Refused> {
        let removing = Removing::new(&self.0, id)?;
        let shelf = self.0.write_shelf().await;
        let removed = tokio::task::spawn_blocking(move || {
            let _shelf = shelf;
            let inner = &removing.inner;
            // Stopping waits for the shelf, not for whoever waits for it too.
            if inner.lock().stopping {
                return Err(Refused::Stopping);
            }
            marketplaces::remove(inner, &removing.id)?;
            {
                let mut held = inner.lock();
                let id = Some(removing.id.as_str());
                held.jobs.retain(|job| job.task.marketplace() != id);
                held.checks.removed(&removing.id);
            }
            inner.publish(true);
            Ok(())
        });
        removed
            .await
            .map_err(|e| Refused::Internal(e.to_string()))?
    }

    /// The id of the unfinished job that is about to do the same as `task`, a user's.
    pub(super) fn unfinished(&self, task: &Task) -> Option<String> {
        self.0.unfinished(&mut self.0.lock(), task)
    }

    /// The id of the new job, or of the one that is about to do the same.
    pub(super) fn enqueue(&self, task: Task) -> Result<String, Refused> {
        let (id, is_new) = self.0.put_in_line(&mut self.0.lock(), task)?;
        if is_new {
            self.0.publish(false);
        }
        Ok(id)
    }

    /// The core stops: drops the job and the check that run, and returns once its processes have been ended
    /// and nothing changes the folders any more.
    pub(crate) async fn shutdown(&self) {
        let mut tasks = {
            let mut held = self.0.lock();
            held.stopping = true;
            std::mem::take(&mut held.tasks)
        };
        tasks.shutdown().await;
        drop(self.0.busy.lock().await);
        drop(self.0.shelf.write().await);
        self.0.project_sync.finished().await;
    }
}

impl Inner {
    pub fn lock(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn publish(&self, done: bool) {
        (self.settings.publish)(EVENT, json!({ "done": done }));
    }

    fn root(&self) -> PathBuf {
        self.settings.data_dir.join("plugins")
    }

    /// Where jobs put what is not finished, each in a folder of its own.
    pub fn work(&self) -> PathBuf {
        self.root().join("work")
    }

    /// The downloaded marketplaces, each in a folder named after its id.
    pub fn marketplaces(&self) -> PathBuf {
        self.root().join("marketplaces")
    }

    /// The Hub's own marketplace, which the agents install from.
    pub fn store(&self) -> PathBuf {
        self.root().join("store")
    }

    /// The folders some agents are given in place of plugin switches.
    pub fn switch_folders(&self) -> SwitchFolders {
        SwitchFolders {
            root: self.root().join("projects"),
            store: self.store(),
        }
    }

    /// `None` before the core serves.
    pub fn project_plugins(self: &Arc<Self>) -> Option<ProjectPlugins> {
        let folders = self.folders.get()?.clone();
        Some(ProjectPlugins {
            inner: self.clone(),
            folders,
        })
    }

    /// The project with the key `key`; `None` when it has no session here.
    pub fn place(&self, key: &str) -> Option<Place> {
        Place::listed(&self.folders.get()?.projects(), key)
    }

    /// The users' own plugins that the Hub's are taking the place of.
    pub fn backups(&self) -> Backups {
        Backups {
            root: self.root().join("backup"),
        }
    }

    /// [`Held::unfinished`]; what a user has taken over is not for [`auto`] to tell of any more.
    fn unfinished(self: &Arc<Self>, held: &mut Held, task: &Task) -> Option<String> {
        let id = held.unfinished(task)?;
        if !held.is_auto(&id) {
            auto::leave_out(self, held, &id);
        }
        Some(id)
    }

    /// The id of the new job, or of the one that is about to do the same, and whether it is new.
    pub fn put_in_line(
        self: &Arc<Self>,
        held: &mut Held,
        task: Task,
    ) -> Result<(String, bool), Refused> {
        if held.stopping {
            return Err(Refused::Stopping);
        }
        if let Task::Refresh(id)
        | Task::Install {
            marketplace: id, ..
        }
        | Task::Update {
            marketplace: id, ..
        }
        | Task::Move {
            marketplace: id, ..
        } = &task
            && held.removing.contains(id)
        {
            return Err(Refused::NotFound);
        }
        if let Some(id) = self.unfinished(held, &task) {
            let is_running = |job: &Job| job.id == id && matches!(job.state, State::Running { .. });
            held.fill.after_job |=
                matches!(task, Task::Fill(_)) && held.jobs.iter().any(is_running);
            return Ok((id, false));
        }
        held.forget_failures(&task);
        let id = ulid::Ulid::new().to_string();
        held.jobs.push(Job {
            id: id.clone(),
            task,
            state: State::Waiting,
        });
        self.start_next(held);
        Ok((id, true))
    }

    /// Whether a job started. Only one runs at a time.
    fn start_next(self: &Arc<Self>, held: &mut Held) -> bool {
        let is_running = |job: &Job| matches!(job.state, State::Running { .. });
        if held.stopping || held.jobs.iter().any(is_running) {
            return false;
        }
        let is_waiting = |job: &&mut Job| matches!(job.state, State::Waiting);
        let Some(job) = held.jobs.iter_mut().find(is_waiting) else {
            return false;
        };
        job.state = State::Running {
            step: job.task.first_step(),
        };
        let (id, task) = (job.id.clone(), job.task.clone());
        // One about the same can have failed while this one waited. What failed in another agent
        // stays: nobody may have seen it yet.
        held.jobs
            .retain(|job| !(job.is_over() && job.task.has_target_of(&task)));
        while held.tasks.try_join_next().is_some() {}
        held.tasks.spawn(run_one(self.clone(), id, task));
        true
    }

    /// Runs `f`, which works on files, on a blocking thread. It goes on when the future is
    /// dropped, and [`Inner::busy`] is held until it has ended.
    pub async fn blocking<T: Send + 'static>(
        &self,
        f: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, Failure> {
        let busy = self.busy.clone().lock_owned().await;
        let done = tokio::task::spawn_blocking(move || {
            let _busy = busy;
            f()
        });
        done.await.map_err(|e| self.internal(e))
    }

    /// For [`Inner::blocking`] work that changes a marketplace's folder or the store: `f` takes
    /// it along.
    pub async fn write_shelf(&self) -> OwnedRwLockWriteGuard<()> {
        self.shelf.clone().write_owned().await
    }

    /// For reading the folders of the marketplaces and the store; taken along like
    /// [`Inner::write_shelf`].
    pub async fn read_shelf(&self) -> OwnedRwLockReadGuard<()> {
        self.shelf.clone().read_owned().await
    }

    pub fn inspected(&self) -> MutexGuard<'_, HashMap<String, Inspected>> {
        self.inspected.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn packed_ids(&self) -> MutexGuard<'_, PackedIds> {
        self.packed_ids.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Held by a request to switch or settle a plugin in the agent with the id `agent`, so that such
    /// requests become jobs in the order they came.
    pub fn turn_of(&self, agent: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut turns = self.turns.lock().unwrap_or_else(|p| p.into_inner());
        turns.retain(|_, turn| Arc::strong_count(turn) > 1);
        turns.entry(agent.to_string()).or_default().clone()
    }

    pub fn driver(&self, kind: &'static dyn AgentKind) -> Driver {
        match &self.settings.drivers {
            Some(drivers) => Driver::Given((drivers.0)(kind.kind())),
            None => Driver::OfKind(kind),
        }
    }

    /// The driver [`Inner::switch_folders`] are made with: of a registered agent that uses
    /// them. `None` when there is none. Blocks.
    pub fn folder_driver(&self) -> Result<Option<Driver>, String> {
        let db = &self.settings.db;
        let records = db.call_blocking(|c| Ok(registry::records(c)))?;
        let records = records.map_err(|e| e.to_string())?;
        let mut drivers = records
            .iter()
            .filter_map(|record| self.settings.kinds.find(&record.kind))
            .map(|kind| self.driver(kind));
        Ok(drivers.find(|driver| driver.get().uses_folders()))
    }

    /// Logs what went wrong, for the user to find there.
    pub fn internal(&self, e: impl std::fmt::Display) -> Failure {
        self.settings.log.error(&format!("plugins: {e}"));
        Failure::internal()
    }

    /// Blocks.
    fn clean_up(&self) -> Result<(), String> {
        self.backups().sweep();
        let rows = self.settings.db.call_blocking(|c| marketplaces::rows(c))?;
        for left in children(&self.work()).unwrap_or_default() {
            // A git that was ended with the core before can still be in it for a moment.
            let _ = remove_folder(&self.work().join(left));
        }
        for folder in children(&self.marketplaces()).unwrap_or_default() {
            if !rows.iter().any(|row| folder == row.id.as_str()) {
                let _ = remove_item(&self.marketplaces().join(folder));
            }
        }
        package::put_right(&self.store());
        package::sweep(&self.store());
        package::rebuild_index(&self.store(), &self.market)?;
        let driver = self.folder_driver()?;
        let installed = package::installed(&self.store());
        let folders = self.switch_folders();
        for why in folders.tidy(&installed, driver.as_ref().map(Driver::get)) {
            self.settings.log.error(&format!("plugins: {why}"));
        }
        Ok(())
    }
}

fn market_name(hub_id: &str) -> String {
    let end = &hub_id[hub_id.len().saturating_sub(6)..];
    format!("alweice-hub-{}", end.to_lowercase())
}

/// Keeps jobs of the marketplace `id` from starting until it is dropped.
struct Removing {
    inner: Arc<Inner>,
    id: String,
}

impl Removing {
    fn new(inner: &Arc<Inner>, id: String) -> Result<Removing, Refused> {
        let mut held = inner.lock();
        if held.stopping {
            return Err(Refused::Stopping);
        }
        let has_job = |job: &Job| job.task.marketplace() == Some(id.as_str()) && !job.is_over();
        if held.jobs.iter().any(has_job) || !held.removing.insert(id.clone()) {
            return Err(Refused::Busy);
        }
        Ok(Removing {
            inner: inner.clone(),
            id,
        })
    }
}

impl Drop for Removing {
    fn drop(&mut self) {
        self.inner.lock().removing.remove(&self.id);
    }
}

/// Ends its job when dropped, so that a job that panics does not keep the others waiting.
struct Turn {
    inner: Arc<Inner>,
    id: String,
    result: Result<(), Failure>,
    /// [`Run::changed`].
    changed: Arc<AtomicBool>,
}

impl Drop for Turn {
    fn drop(&mut self) {
        let mut checks = false;
        let started = {
            let mut held = self.inner.lock();
            if held.stopping {
                return;
            }
            let place = |held: &Held| held.jobs.iter().position(|job| job.id == self.id);
            if place(&held).is_none() {
                return;
            }
            held.fill.job_ended();
            let (why, changed) = (self.result.as_ref().err(), &self.changed);
            let changed = changed.load(Ordering::SeqCst);
            auto::job_ended(&self.inner, &mut held, &self.id, why, changed);
            // Not before: that can have dropped jobs that failed.
            let Some(at) = place(&held) else {
                return;
            };
            let log = &self.inner.settings.log;
            let what = format!("plugin job {} {}", self.id, held.jobs[at].task.kind());
            if matches!(held.jobs[at].task, Task::Fill(_))
                && std::mem::take(&mut held.fill.after_job)
            {
                fill::start(&self.inner, &mut held, fill::Look::All);
            }
            match std::mem::replace(&mut self.result, Ok(())) {
                Ok(()) => {
                    log.info(&format!("{what} done"));
                    let job = held.jobs.remove(at);
                    if let Task::Refresh(marketplace) = &job.task {
                        checks = checks::start_rest(&self.inner, &mut held, marketplace);
                    }
                }
                Err(why) => {
                    // Not the message: git's can name the address.
                    log.info(&format!("{what} failed: {}", why.code));
                    let at_now = Instant::now();
                    held.jobs[at].state = State::Failed { why, at: at_now };
                }
            }
            self.inner.start_next(&mut held)
        };
        self.inner.publish(true);
        self.inner.project_sync.wake();
        if started || checks {
            self.inner.publish(false);
        }
    }
}

/// What a job's work gets.
pub(super) struct Run {
    pub inner: Arc<Inner>,
    id: String,
    /// A new empty folder, deleted after the job.
    pub work: PathBuf,
    /// Set in the blocking work that makes the job's change, once it is made: a job whose time
    /// is up right then has worked all the same.
    pub changed: Arc<AtomicBool>,
}

impl Run {
    pub fn downloading(&self) {
        self.at_step(DOWNLOADING);
    }

    /// The job has downloaded what it needs and goes on to change the agents.
    pub fn installing(&self) {
        self.at_step(INSTALLING);
    }

    /// [`Run::installing`] for an update.
    pub fn updating(&self) {
        self.at_step(UPDATING);
    }

    /// [`Run::installing`] for a move.
    pub fn moving(&self) {
        self.at_step(MOVING);
    }

    fn at_step(&self, step: &'static str) {
        {
            let mut held = self.inner.lock();
            let mut jobs = held.jobs.iter_mut();
            let Some(job) = jobs.find(|job| job.id == self.id) else {
                return;
            };
            if matches!(job.state, State::Running { step: now } if now == step) {
                return;
            }
            job.state = State::Running { step };
        }
        self.inner.publish(false);
    }
}

async fn run_one(inner: Arc<Inner>, id: String, task: Task) {
    let work = inner.work().join(&id);
    let mut turn = Turn {
        inner: inner.clone(),
        id: id.clone(),
        result: Err(Failure::internal()),
        changed: Arc::default(),
    };
    let run = Run {
        inner: inner.clone(),
        id,
        work: work.clone(),
        changed: turn.changed.clone(),
    };
    if task.is_auto() {
        match auto::is_wanted(&inner, &task).await {
            Ok(true) => {}
            Ok(false) => {
                auto::leave_out(&inner, &mut inner.lock(), &turn.id);
                turn.result = Ok(());
                return;
            }
            Err(why) => {
                turn.result = Err(why);
                return;
            }
        }
    }
    if let Some(plugin) = task.needs()
        && let Err(refused) = removals::refuse_marked(&inner, plugin).await
    {
        turn.result = Err(match refused {
            Refused::Internal(e) => inner.internal(e),
            _ => errors::plugin_removing().into(),
        });
        return;
    }
    // These keep the time of each agent themselves.
    match &task {
        Task::Update {
            marketplace,
            plugin,
            is_auto,
            ..
        } => {
            turn.result = updates::update(&run, marketplace, plugin, *is_auto).await;
            return;
        }
        Task::Move {
            marketplace,
            plugin,
            agents,
            project,
            ..
        } => {
            turn.result = match (project, agents.as_slice()) {
                (Some(project), [agent]) => {
                    let from = project_moves::From {
                        marketplace: marketplace.clone(),
                        plugin: plugin.clone(),
                        agent: agent.clone(),
                    };
                    project_moves::move_to_hub(&run, from, project).await
                }
                _ => moves::move_to_hub(&run, marketplace, plugin, agents).await,
            };
            return;
        }
        Task::Settle {
            marketplace,
            plugin,
            agent,
            is_auto,
        } => {
            turn.result = match is_auto {
                true => updates::settle_again(&inner, plugin, agent).await,
                false => updates::settle(&run, marketplace, plugin, agent).await,
            };
            return;
        }
        Task::GoOn => {
            turn.result = updates::go_on(&inner).await;
            return;
        }
        Task::Fill(failures) => {
            turn.result = fill::fill(&inner, failures.clone()).await;
            return;
        }
        Task::Switch {
            plugin, agent, on, ..
        } => {
            if let Err(why) = updates::settle_first(&inner, plugin, agent, *on).await {
                turn.result = Err(why);
                return;
            }
        }
        _ => {}
    }
    let removed = match &task {
        Task::Remove { plugin, .. } => Some(plugin.clone()),
        _ => None,
    };
    let changed = run.changed.clone();
    turn.result = in_time(&inner, &work, &changed, async {
        match task {
            Task::Add(address) => marketplaces::add(&run, &address).await,
            Task::Refresh(id) => marketplaces::refresh(&run, &id).await,
            Task::Install {
                marketplace,
                plugin,
                ..
            } => installed::install(&run, &marketplace, &plugin).await,
            Task::Update { .. }
            | Task::Move { .. }
            | Task::Settle { .. }
            | Task::GoOn
            | Task::Fill(_) => Ok(()),
            Task::Switch {
                marketplace,
                plugin,
                agent,
                on,
            } => installed::switch(&run, &marketplace, &plugin, &agent, on).await,
            Task::Remove {
                marketplace,
                plugin,
            } => installed::remove(&run, &marketplace, &plugin).await,
        }
    })
    .await;
    // Not in the job's own work: that is dropped when its time is up.
    if let (Some(plugin), Err(why)) = (removed, &turn.result) {
        removals::keep_error(&inner, &plugin, why).await;
    }
}

/// Runs `what`, which works in `work`: a folder made before and deleted after it. When it takes
/// longer than [`Settings::limit`] it has failed, unless it had set `changed` by then.
pub(super) async fn in_time(
    inner: &Inner,
    work: &Path,
    changed: &AtomicBool,
    what: impl Future<Output = Result<(), Failure>>,
) -> Result<(), Failure> {
    let result = tokio::time::timeout(inner.settings.limit, async {
        let work = work.to_path_buf();
        let made = inner.blocking(move || fs::create_dir_all(work)).await?;
        made.map_err(|e| inner.internal(e))?;
        what.await
    })
    .await;
    let result = match result {
        Ok(result) => result,
        Err(_) => {
            drop(inner.busy.lock().await);
            if changed.load(Ordering::SeqCst) {
                Ok(())
            } else {
                Err(Failure::timed_out())
            }
        }
    };
    // What cannot be deleted is left for the next start.
    let work = work.to_path_buf();
    let _ = inner.blocking(move || remove_folder(&work)).await;
    result
}

/// Deletes the folder `path`; one that is not there is fine. Blocks.
pub(super) fn remove_folder(path: &Path) -> io::Result<()> {
    patiently(|| match remove_item(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        result => result,
    })
}

/// Moves a folder to a name that is free. Blocks.
pub(super) fn move_folder(from: &Path, to: &Path) -> io::Result<()> {
    patiently(|| hub_platform::rename_no_replace(from, to))
}

/// Why [`swap`] left everything as it was.
pub(super) enum NotSwapped {
    /// The folder in the place could not be moved away.
    Old(io::Error),
    /// The new one could not be moved there.
    New(io::Error),
    /// What `keep` said.
    Keep(String),
}

/// Puts the folder `new` in the place of `current`, which goes to `old`, and then calls `keep`.
/// After an error `current` is as it was. `move_to` is [`move_folder`]. Blocks.
pub(super) fn swap(
    new: &Path,
    current: &Path,
    old: &Path,
    move_to: &dyn Fn(&Path, &Path) -> io::Result<()>,
    keep: impl FnOnce() -> Result<(), String>,
) -> Result<(), NotSwapped> {
    // Someone may have deleted it: then this puts it back.
    let is_there = fs::symlink_metadata(current).is_ok();
    if is_there {
        move_to(current, old).map_err(NotSwapped::Old)?;
    }
    let placed = move_to(new, current).map_err(NotSwapped::New);
    let is_placed = placed.is_ok();
    placed
        .and_then(|()| keep().map_err(NotSwapped::Keep))
        .inspect_err(|_| {
            if is_placed {
                let _ = move_to(current, new);
            }
            if is_there {
                let _ = move_to(old, current);
            }
        })
}

#[cfg(test)]
mod tests;
