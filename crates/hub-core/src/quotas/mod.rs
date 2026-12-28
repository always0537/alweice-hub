//! The quota service (DESIGN-17 C3): the latest quota and error of each agent that has a
//! session in the list, kept in memory only (PRD-17 decision 13). Fed by the windows a turn
//! brings (I1) and by reading an agent's quota once (I2); shown by `GET /api/quotas` and sent as
//! `agent.quota` when an entry changes (I3).
//!
//! The sessions talk to it through [`Quotas`] (I5): each call only puts a message in its
//! channel. One task (started by `Sessions::start_quotas`) takes the messages one at a time and
//! runs the reads, at most one per agent at a time. It reads an agent's quota when the first
//! browser connects (or at the start, when one is connected already), when the agent's first
//! session comes while a browser is connected, after each turn of a kind whose turns bring no
//! quota ([`QuotaReader::reads_after_turn`]), and every [`IDLE_EVERY`] while a browser is
//! connected and none of the agent's turns runs (not before the time a `retry_after` asked
//! for). Only a browser's event socket counts (`AppState::browsers`), not the CLI's.
//!
//! An agent about to spend its account's extra usage is held back ([`pause`], PRD-58): its working
//! sessions are stopped and new work is refused, until the plan resets or the user lets it go on
//! ([`Quotas::allow_extra`], forgotten when the core stops). So while an agent whose account has
//! extra usage works, its quota is also read every [`BUSY_EVERY`], browser or not: a turn may
//! bring none for a long time.
//!
//! A read looks at the agent's status first (PRD-17 decision 16): a folder that is gone or an
//! account not signed in is not read, nor an agent whose CLI is missing when reading needs it.
//! Once reading says an agent with a sign-in file ([`QuotaReader::sign_in_file`]) is not signed
//! in, it is not read again until that file changes.
//!
//! When the agent's account changes ([`Quotas::account_changed`]) everything known of the old
//! one goes, the read in progress included, and the quota is read anew at once, browser or not.
//! A session whose CLI started before that still uses the old account and brings its quota with
//! every turn: those windows are not taken until the session is started again.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, SystemTime};

use hub_agent::quota::{
    BoxFuture, ExtraUsage, MAIN_GROUP, Quota, QuotaError, QuotaGroup, QuotaReader, QuotaWindow,
};
use hub_agent::{AgentEnv, AgentKind, Kinds, Status, dir_path};
use serde::Serialize;
use tokio::sync::{mpsc, watch};
use tokio::task::{AbortHandle, JoinError, JoinSet};
use tokio::time::{Instant, MissedTickBehavior};

use self::pause::{Pause, pause_at};
use crate::clock::Clock;
use crate::log::Log;
use crate::sessions::Sessions;

pub(crate) mod api;
pub(crate) mod pause;
#[cfg(feature = "test-hooks")]
pub(crate) mod script;

#[cfg(test)]
mod tests;

/// One agent's entry of `GET /api/quotas` and `agent.quota`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentQuotaView {
    pub agent_id: String,
    pub quota: Option<Quota>,
    pub updated_at: Option<i64>,
    pub error: Option<QuotaErrorView>,
    /// Why the agent's work is held back; left out while it is not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paused: Option<Pause>,
}

/// JSON: `{"kind":"not_signed_in","hint":"…"}`, `{"kind":"stale"}`, `{"kind":"unavailable","message":"…"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum QuotaErrorView {
    NotSignedIn { hint: Option<String> },
    Stale,
    Unavailable { message: String },
}

/// What started a read; written in its log line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Trigger {
    Idle,
    Turn,
    Connect,
    Start,
    New,
    SignIn,
    Busy,
}

impl Trigger {
    /// The word in the log line.
    fn name(self) -> &'static str {
        match self {
            Trigger::Idle => "idle",
            Trigger::Turn => "turn",
            Trigger::Connect => "connect",
            Trigger::Start => "start",
            Trigger::New => "new",
            Trigger::SignIn => "sign_in",
            Trigger::Busy => "busy",
        }
    }
}

/// Reads an agent's quota in place of its `QuotaReader` (tests; PRD17-S3b's quota script).
/// Called with the agent's id.
pub(crate) type ReadOverride =
    Arc<dyn Fn(String) -> BoxFuture<'static, Result<Quota, QuotaError>> + Send + Sync>;

/// How long an agent idles before its quota is read again (PRD-17 decision 15).
pub(crate) const IDLE_EVERY: Duration = Duration::from_secs(15 * 60);

/// How long an agent that may spend extra usage works before its quota is read again (PRD-58).
pub(crate) const BUSY_EVERY: Duration = Duration::from_secs(2 * 60);

/// The start of one read, noted for a test (`TestHooks::quota_starts`; test builds only).
#[cfg(feature = "test-hooks")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadStart {
    pub agent_id: String,
    /// The word of its log line (`idle`, `connect`, ...).
    pub trigger: &'static str,
    /// When it started: the moment the entry's `last_at` was set to.
    pub at: std::time::Instant,
}

/// Where the service notes the start of every read, in order, when a test asks.
#[cfg(feature = "test-hooks")]
pub type ReadStarts = Arc<Mutex<Vec<ReadStart>>>;

/// The longest `retry_after` heeded, in seconds (a year).
const LONGEST_WAIT: u64 = 365 * 24 * 60 * 60;

pub(crate) struct QuotaSettings {
    /// `<data_dir>/quota-probe`, handed to `QuotaReader::read`.
    pub probe_dir: PathBuf,
    /// When set, every read goes through it instead of the agent's `QuotaReader`.
    pub reader_override: Option<ReadOverride>,
    /// How long an agent idles before its quota is read again ([`IDLE_EVERY`] but in tests).
    pub idle: Duration,
    /// How many browsers have an event socket open (`AppState::browsers`). The service ends
    /// once its sender is gone.
    pub browsers: watch::Receiver<usize>,
    /// When set, the start of every read is noted there (`TestHooks::quota_starts`).
    #[cfg(feature = "test-hooks")]
    pub read_starts: Option<ReadStarts>,
}

/// An agent with a session in the list (`Sessions::agents_with_sessions`).
pub(crate) struct QuotaAgent {
    pub id: String,
    pub kind: String,
    /// The agent's folder; `None` for its kind's default folder.
    pub dir: Option<PathBuf>,
}

/// What the sessions (and the reads' starters) tell the service (I5).
enum Message {
    /// A turn brought these windows (I1); `started` is when the session's CLI was started.
    Observe {
        agent_id: String,
        windows: Vec<QuotaWindow>,
        extra: Option<ExtraUsage>,
        started: Instant,
    },
    /// A turn of one of the agent's sessions ended (or its CLI ended during one).
    TurnEnded { agent_id: String },
    /// A session was put in the list or taken off it.
    SessionsChanged,
    /// Read the agent's quota once.
    Read { agent_id: String, trigger: Trigger },
    /// The agent was signed in anew at `at`.
    AccountChanged { agent_id: String, at: Instant },
}

/// One tracked agent.
struct Entry {
    view: AgentQuotaView,
    kind: &'static dyn AgentKind,
    reader: &'static dyn QuotaReader,
    dir: Option<PathBuf>,
    /// When a read last started or a turn last brought windows.
    last_at: Option<Instant>,
    /// No idle read before this (a read asked to wait: `retry_after`).
    retry_until: Option<Instant>,
    /// When a turn last brought each window: (group id, window id) → when.
    turn_windows: HashMap<(String, String), Instant>,
    /// The number of the read in progress (see [`State::reads`]); `None` when none runs.
    reading: Option<u64>,
    /// The read to run once the one in progress is over (the last trigger asked for).
    again: Option<Trigger>,
    /// `Some` while reading waits for the sign-in file to change: the time it was last changed
    /// when reading said the account is not signed in (`None` when there was no file).
    hold: Option<Option<SystemTime>>,
    /// Up to which reset the user let the agent spend extra usage.
    allowed_until: Option<i64>,
}

impl Entry {
    fn update_pause(&mut self, now: i64) {
        let quota = self.view.quota.as_ref();
        self.view.paused = quota.and_then(|quota| pause_at(quota, self.allowed_until, now));
    }
}

/// What the service holds, behind its lock.
#[derive(Default)]
struct State {
    /// The tracked agents, by id (so a snapshot is in id order).
    entries: BTreeMap<String, Entry>,
    /// How many reads were started: the number of the last one. A read's result is taken only
    /// by the entry that started it (not by one made anew for the same agent meanwhile).
    reads: u64,
    /// When each agent's account last changed. Not in its entry: there is none yet while the
    /// agent's first session is starting, with the old account.
    account_changes: HashMap<String, Instant>,
}

/// The quota service. Lives in `Sessions` (`Sessions::quotas`); its task holds the sessions
/// weakly and ends once they are dropped, or at [`Quotas::shutdown`].
pub(crate) struct Quotas {
    log: Log,
    clock: Arc<dyn Clock>,
    /// `None` when the home folder cannot be found.
    env: Option<AgentEnv>,
    kinds: Kinds,
    state: Mutex<State>,
    sender: mpsc::UnboundedSender<Message>,
    /// Taken by the task when it starts; the messages sent before wait in it.
    receiver: Mutex<Option<mpsc::UnboundedReceiver<Message>>>,
    /// Set once the core stops.
    stop: watch::Sender<bool>,
    /// The agents of every `turn_ended` the task took, in order (tests of I5 only).
    #[cfg(test)]
    turn_ends: Mutex<Vec<String>>,
}

/// The reads in progress, owned by the service's task: dropping it (when the task ends)
/// aborts them, which drops their futures (and kills a CLI a read runs).
struct Reads {
    tasks: JoinSet<Outcome>,
    started: HashMap<tokio::task::Id, Started>,
    probe_dir: PathBuf,
    reader_override: Option<ReadOverride>,
    /// See [`QuotaSettings::read_starts`].
    #[cfg(feature = "test-hooks")]
    read_starts: Option<ReadStarts>,
}

/// A read in progress.
struct Started {
    agent_id: String,
    number: u64,
    trigger: Trigger,
    at: Instant,
    task: AbortHandle,
}

/// What one read needs, taken from the entry when it starts.
struct Job {
    agent_id: String,
    env: Option<AgentEnv>,
    kind: &'static dyn AgentKind,
    reader: &'static dyn QuotaReader,
    dir: Option<PathBuf>,
    probe_dir: PathBuf,
    reader_override: Option<ReadOverride>,
}

impl Quotas {
    pub(crate) fn new(
        log: Log,
        clock: Arc<dyn Clock>,
        env: Option<AgentEnv>,
        kinds: Kinds,
    ) -> Quotas {
        let (sender, receiver) = mpsc::unbounded_channel();
        Quotas {
            log,
            clock,
            env,
            kinds,
            state: Mutex::default(),
            sender,
            receiver: Mutex::new(Some(receiver)),
            stop: watch::Sender::new(false),
            #[cfg(test)]
            turn_ends: Mutex::default(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Hands a message to the task; dropped once the task is gone.
    fn send(&self, message: Message) {
        let _ = self.sender.send(message);
    }

    /// A turn of one of the agent's sessions brought these windows (I1) and what it said of extra
    /// usage; `started` is a moment before that session's CLI was started.
    pub(crate) fn observe(
        &self,
        agent_id: &str,
        windows: Vec<QuotaWindow>,
        extra: Option<ExtraUsage>,
        started: Instant,
    ) {
        self.send(Message::Observe {
            agent_id: agent_id.to_string(),
            windows,
            extra,
            started,
        });
    }

    /// Why the agent's work is held back now, if it is.
    pub(crate) fn paused(&self, agent_id: &str) -> Option<Pause> {
        let state = self.lock();
        let paused = state.entries.get(agent_id)?.view.paused;
        // The next tick takes it off once its time has come.
        paused.filter(|pause| pause.until > self.clock.now())
    }

    /// Lets the agent spend extra usage until the reset its work is held back for; `false` when
    /// it is not held back.
    pub(crate) fn allow_extra(&self, sessions: &Sessions, agent_id: &str) -> bool {
        let mut state = self.lock();
        let Some(entry) = state.entries.get_mut(agent_id) else {
            return false;
        };
        let Some(pause) = entry.view.paused else {
            return false;
        };
        entry.allowed_until = Some(pause.until);
        entry.update_pause(self.clock.now());
        publish(sessions, &entry.view);
        true
    }

    /// Takes off the pauses whose time has come, and stops the work of every agent held back:
    /// also work that began since, such as a turn the agent started by itself.
    fn enforce(&self, sessions: &Sessions) {
        let now = self.clock.now();
        let mut paused = Vec::new();
        for (id, entry) in &mut self.lock().entries {
            let before = entry.view.paused;
            entry.update_pause(now);
            if entry.view.paused != before {
                publish(sessions, &entry.view);
            }
            if let Some(pause) = entry.view.paused {
                paused.push((id.clone(), pause));
            }
        }
        // Without the service's lock: it takes the sessions' own.
        for (id, pause) in paused {
            let stopped = sessions.stop_work(&id, stop_reason(pause));
            if stopped > 0 {
                self.log.info(&format!(
                    "Stopped {stopped} sessions of agent {id}: {}",
                    stop_reason(pause)
                ));
            }
        }
    }

    /// The agent was just signed in anew: its quota is another account's from now on.
    pub(crate) fn account_changed(&self, agent_id: &str) {
        self.send(Message::AccountChanged {
            agent_id: agent_id.to_string(),
            at: Instant::now(),
        });
    }

    /// A turn of one of the agent's sessions ended, or its CLI ended during a turn.
    pub(crate) fn turn_ended(&self, agent_id: &str) {
        self.send(Message::TurnEnded {
            agent_id: agent_id.to_string(),
        });
    }

    /// A session was put in the list or taken off it: the task lists the agents again.
    pub(crate) fn sessions_changed(&self) {
        self.send(Message::SessionsChanged);
    }

    /// Reads the agent's quota once: nothing for an agent not tracked; while a read of it
    /// runs, once more after it (with the last trigger asked for).
    // PRD17-S3b starts the reads; until then only tests do.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn read_now(&self, agent_id: &str, trigger: Trigger) {
        self.send(Message::Read {
            agent_id: agent_id.to_string(),
            trigger,
        });
    }

    /// Stops the task (the core stops); the reads in progress are dropped.
    pub(crate) fn shutdown(&self) {
        self.stop.send_replace(true);
    }

    /// The agents of every `turn_ended` the task took so far, in order.
    #[cfg(test)]
    pub(crate) fn turn_ends(&self) -> Vec<String> {
        self.turn_ends
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// The `seq` of the bus (`seq_now`) and every entry, in `agent_id` order, both taken under
    /// the service's lock: every `agent.quota` sent after this `seq` is newer than the entries.
    pub(crate) fn snapshot(&self, seq_now: impl Fn() -> u64) -> (u64, Vec<AgentQuotaView>) {
        let state = self.lock();
        let seq = seq_now();
        (
            seq,
            state.entries.values().map(|e| e.view.clone()).collect(),
        )
    }

    /// Takes one message; `browsers` is how many browsers the task knows to be connected.
    async fn handle(
        &self,
        sessions: &Sessions,
        message: Message,
        reads: &mut Reads,
        browsers: usize,
    ) {
        match message {
            Message::SessionsChanged => {
                let new = self.reload(sessions).await;
                // An agent's first session: read it now, while someone looks.
                if browsers > 0 {
                    for id in new {
                        self.start_read(&id, Trigger::New, reads);
                    }
                }
            }
            Message::Observe {
                agent_id,
                windows,
                extra,
                started,
            } => self.take_windows(sessions, &agent_id, &windows, extra, started),
            Message::TurnEnded { agent_id } => self.note_turn_end(&agent_id, reads),
            Message::Read { agent_id, trigger } => self.start_read(&agent_id, trigger, reads),
            Message::AccountChanged { agent_id, at } => {
                self.change_account(sessions, &agent_id, at, reads)
            }
        }
    }

    /// Forgets what is known of the agent's old account, sends the empty entry (even when it
    /// was empty already) and reads the new account's quota.
    fn change_account(&self, sessions: &Sessions, agent_id: &str, at: Instant, reads: &mut Reads) {
        {
            let mut state = self.lock();
            state.account_changes.insert(agent_id.to_string(), at);
            let Some(entry) = state.entries.get_mut(agent_id) else {
                return;
            };
            // Aborted, not left to end: at most one read of an agent runs at a time.
            for read in reads.started.values().filter(|r| r.agent_id == agent_id) {
                read.task.abort();
            }
            entry.reading = None;
            entry.again = None;
            entry.hold = None;
            entry.retry_until = None;
            entry.turn_windows.clear();
            entry.view.quota = None;
            entry.view.updated_at = None;
            entry.view.error = None;
            entry.view.paused = None;
            entry.allowed_until = None;
            publish(sessions, &entry.view);
        }
        self.start_read(agent_id, Trigger::SignIn, reads);
    }

    /// Reads the quota of every agent idle for `idle`: no read of it runs or ran since, none
    /// of its turns runs, and no read asked to wait longer.
    fn read_idle(&self, sessions: &Sessions, idle: Duration, reads: &mut Reads) {
        let now = Instant::now();
        let due: Vec<String> = self
            .lock()
            .entries
            .iter()
            .filter(|(_, e)| {
                e.reading.is_none()
                    && e.retry_until.is_none_or(|until| until <= now)
                    && e.last_at.is_none_or(|at| now.duration_since(at) >= idle)
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in due {
            // Asked without the service's lock: it takes the sessions' own.
            if !sessions.turn_running(&id) {
                self.start_read(&id, Trigger::Idle, reads);
            }
        }
    }

    /// Reads the quota of every agent that works and may spend extra usage, `every` after the
    /// last time it was read or a turn brought it.
    fn read_busy(&self, sessions: &Sessions, every: Duration, reads: &mut Reads) {
        let now = Instant::now();
        let due: Vec<String> = self
            .lock()
            .entries
            .iter()
            .filter(|(_, e)| {
                let quota = e.view.quota.as_ref();
                e.reading.is_none()
                    && quota.is_some_and(|q| q.extra.is_some_and(|x| x.available))
                    && e.retry_until.is_none_or(|until| until <= now)
                    && e.last_at.is_none_or(|at| now.duration_since(at) >= every)
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in due {
            if sessions.working(&id) {
                self.start_read(&id, Trigger::Busy, reads);
            }
        }
    }

    /// Reads every tracked agent's quota.
    fn read_all(&self, trigger: Trigger, reads: &mut Reads) {
        let ids: Vec<String> = self.lock().entries.keys().cloned().collect();
        for id in ids {
            self.start_read(&id, trigger, reads);
        }
    }

    /// Tracks the agents with a session in the list: a new one gets an empty entry, the entry
    /// of one that has none any more goes (no message: the browsers follow the session list;
    /// a read of it that is still running is not taken). An agent of a kind this version
    /// lacks, or with no quota, is not tracked. Returns the agents tracked anew.
    async fn reload(&self, sessions: &Sessions) -> Vec<String> {
        let agents = match sessions.agents_with_sessions().await {
            Ok(agents) => agents,
            Err(e) => {
                self.log
                    .error(&format!("Couldn't list the agents for their quotas: {e}"));
                return Vec::new();
            }
        };
        let mut state = self.lock();
        let ids: HashSet<&str> = agents.iter().map(|a| a.id.as_str()).collect();
        state.entries.retain(|id, _| ids.contains(id.as_str()));
        let mut new = Vec::new();
        for agent in agents {
            if state.entries.contains_key(&agent.id) {
                continue;
            }
            let Some(kind) = self.kinds.find(&agent.kind) else {
                continue;
            };
            let Some(reader) = kind.quota() else {
                continue;
            };
            let entry = Entry {
                view: AgentQuotaView {
                    agent_id: agent.id.clone(),
                    quota: None,
                    updated_at: None,
                    error: None,
                    paused: None,
                },
                kind,
                reader,
                dir: agent.dir,
                last_at: None,
                retry_until: None,
                turn_windows: HashMap::new(),
                reading: None,
                again: None,
                hold: None,
                allowed_until: None,
            };
            new.push(agent.id.clone());
            state.entries.insert(agent.id, entry);
        }
        new
    }

    /// Merges a turn's windows into the agent's quota (not logged), unless the session's CLI
    /// was `started` before the agent's account changed.
    fn take_windows(
        &self,
        sessions: &Sessions,
        agent_id: &str,
        windows: &[QuotaWindow],
        extra: Option<ExtraUsage>,
        started: Instant,
    ) {
        if windows.is_empty() && extra.is_none() {
            return;
        }
        let mut state = self.lock();
        if state
            .account_changes
            .get(agent_id)
            .is_some_and(|changed| started <= *changed)
        {
            return;
        }
        let Some(entry) = state.entries.get_mut(agent_id) else {
            return;
        };
        let before = entry.view.clone();
        let now = Instant::now();
        entry.view.quota = Some(merge_turn(entry.view.quota.take(), windows, extra));
        for window in windows {
            entry
                .turn_windows
                .insert((MAIN_GROUP.to_string(), window.id.clone()), now);
        }
        entry.last_at = Some(now);
        entry.view.updated_at = Some(self.clock.now());
        entry.view.error = None;
        entry.update_pause(self.clock.now());
        if entry.view != before {
            publish(sessions, &entry.view);
        }
    }

    /// A turn ended: the quota of an agent whose turns bring none is read (whether or not a
    /// browser is connected).
    fn note_turn_end(&self, agent_id: &str, reads: &mut Reads) {
        #[cfg(test)]
        self.turn_ends
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(agent_id.to_string());
        let after_turn = self
            .lock()
            .entries
            .get(agent_id)
            .is_some_and(|e| e.reader.reads_after_turn());
        if after_turn {
            self.start_read(agent_id, Trigger::Turn, reads);
        }
    }

    /// Starts a read of the agent's quota, unless one runs already (then it is read again
    /// once that one is over).
    fn start_read(&self, agent_id: &str, trigger: Trigger, reads: &mut Reads) {
        let mut state = self.lock();
        let number = state.reads + 1;
        let Some(entry) = state.entries.get_mut(agent_id) else {
            return;
        };
        if entry.reading.is_some() {
            entry.again = Some(trigger);
            return;
        }
        // Not signed in: nothing until the account signs in again (not logged).
        if let Some(held) = entry.hold {
            if self.sign_in_time(entry.reader) == held {
                return;
            }
            entry.hold = None;
        }
        let at = Instant::now();
        entry.reading = Some(number);
        entry.last_at = Some(at);
        #[cfg(feature = "test-hooks")]
        if let Some(starts) = &reads.read_starts {
            starts
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .push(ReadStart {
                    agent_id: agent_id.to_string(),
                    trigger: trigger.name(),
                    at: at.into_std(),
                });
        }
        let job = Job {
            agent_id: agent_id.to_string(),
            env: self.env.clone(),
            kind: entry.kind,
            reader: entry.reader,
            dir: entry.dir.clone(),
            probe_dir: reads.probe_dir.clone(),
            reader_override: reads.reader_override.clone(),
        };
        state.reads = number;
        let task = reads.tasks.spawn(outcome(job));
        reads.started.insert(
            task.id(),
            Started {
                agent_id: agent_id.to_string(),
                number,
                trigger,
                at,
                task,
            },
        );
    }

    /// Takes the result of a read into the entry that started it (dropped when that entry is
    /// gone), writes its log line, and starts the read asked for meanwhile.
    fn finish_read(
        &self,
        sessions: &Sessions,
        done: Result<(tokio::task::Id, Outcome), JoinError>,
        reads: &mut Reads,
    ) {
        let (id, result) = match done {
            Ok((id, result)) => (id, Some(result)),
            Err(e) => (e.id(), None),
        };
        let Some(read) = reads.started.remove(&id) else {
            return;
        };
        let again = {
            let mut state = self.lock();
            let Some(entry) = state
                .entries
                .get_mut(&read.agent_id)
                .filter(|e| e.reading == Some(read.number))
            else {
                return;
            };
            entry.reading = None;
            match result {
                Some(result) => self.take_result(sessions, entry, &read, result),
                None => self.log.error(&format!(
                    "Reading the quota of agent {} failed: the read panicked",
                    read.agent_id
                )),
            }
            entry.again.take()
        };
        if let Some(trigger) = again {
            self.start_read(&read.agent_id, trigger, reads);
        }
    }

    /// A read's result: a quota is merged in (the windows a turn brought after the read
    /// started stay); an error leaves the last quota and its time. One log line; `agent.quota`
    /// when the entry changed. Reading (not the status) saying the account is not signed in
    /// holds the reads of an agent with a sign-in file.
    fn take_result(&self, sessions: &Sessions, entry: &mut Entry, read: &Started, done: Outcome) {
        let Outcome { result, read_done } = done;
        if read_done && result == Err(QuotaError::NotSignedIn) {
            let file = self
                .env
                .as_ref()
                .and_then(|env| entry.reader.sign_in_file(&env.home));
            if file.is_some() {
                entry.hold = Some(self.sign_in_time(entry.reader));
            }
        }
        let before = entry.view.clone();
        let outcome = match result {
            Ok(quota) => {
                let merged = merge_query(
                    entry.view.quota.as_ref(),
                    quota,
                    read.at,
                    &entry.turn_windows,
                );
                entry.view.quota = Some(merged);
                entry.view.updated_at = Some(self.clock.now());
                entry.view.error = None;
                entry.update_pause(self.clock.now());
                "ok".to_string()
            }
            Err(QuotaError::NotSignedIn) => {
                entry.view.error = Some(QuotaErrorView::NotSignedIn {
                    hint: self.sign_in_hint(entry),
                });
                "not_signed_in".to_string()
            }
            Err(QuotaError::Stale) => {
                entry.view.error = Some(QuotaErrorView::Stale);
                "stale".to_string()
            }
            Err(QuotaError::Unavailable {
                message,
                retry_after,
            }) => {
                if let Some(seconds) = retry_after {
                    // At most a year: far enough, and never past what an `Instant` holds.
                    let wait = Duration::from_secs(seconds.min(LONGEST_WAIT));
                    entry.retry_until = Some(Instant::now() + wait);
                }
                let outcome = if message.is_empty() {
                    "unavailable".to_string()
                } else {
                    format!("unavailable: {message}")
                };
                entry.view.error = Some(QuotaErrorView::Unavailable { message });
                outcome
            }
        };
        self.log.info(&format!(
            "quota {} {} {} {outcome}",
            read.agent_id,
            entry.kind.kind(),
            read.trigger.name()
        ));
        if entry.view != before {
            publish(sessions, &entry.view);
        }
    }

    /// When the reader's sign-in file was last changed; `None` without one (or without a home
    /// folder). Only the file's metadata is read.
    fn sign_in_time(&self, reader: &dyn QuotaReader) -> Option<SystemTime> {
        let file = reader.sign_in_file(&self.env.as_ref()?.home)?;
        std::fs::metadata(file).and_then(|m| m.modified()).ok()
    }

    /// What to do to sign the agent in (its kind's `Not signed in` hint for its folder).
    fn sign_in_hint(&self, entry: &Entry) -> Option<String> {
        let env = self.env.as_ref()?;
        let dir = dir_path(entry.kind, &env.home, entry.dir.as_deref());
        entry
            .kind
            .hint(Status::NotSignedIn, &dir, entry.dir.is_none())
    }
}

/// What a session stopped for `pause` ended with.
fn stop_reason(pause: Pause) -> &'static str {
    if pause.spending {
        "stopped, as it began to use extra usage"
    } else {
        "stopped before it uses extra usage"
    }
}

/// The result of one read.
struct Outcome {
    result: Result<Quota, QuotaError>,
    /// Whether the quota was read; `false` when the result came from the agent's status.
    read_done: bool,
}

/// The result of one read. Without a home folder nothing is read; the agent's status comes
/// first: a folder that is gone, an account not signed in, or a missing CLI the reader needs
/// is the result (and nothing is read).
async fn outcome(job: Job) -> Outcome {
    let unread = |result| Outcome {
        result,
        read_done: false,
    };
    let Some(env) = job.env else {
        return unread(Err(QuotaError::unavailable(hub_platform::NO_HOME_MESSAGE)));
    };
    let (kind, dir) = (job.kind, job.dir.clone());
    let looked_at = env.clone();
    // It looks at files and PATH: not on the runtime's threads.
    let status =
        tokio::task::spawn_blocking(move || hub_agent::status(kind, &looked_at, dir.as_deref()))
            .await
            .unwrap_or(Status::Ok);
    let hint = || {
        let path = dir_path(kind, &env.home, job.dir.as_deref());
        kind.hint(status, &path, job.dir.is_none())
            .unwrap_or_default()
    };
    match status {
        Status::DirMissing => return unread(Err(QuotaError::unavailable(hint()))),
        Status::NotSignedIn => return unread(Err(QuotaError::NotSignedIn)),
        Status::CliNotFound if job.reader.needs_cli() => {
            return unread(Err(QuotaError::unavailable(hint())));
        }
        Status::Ok | Status::CliNotFound => {}
    }
    let result = match job.reader_override {
        Some(read) => read(job.agent_id).await,
        None => {
            job.reader
                .read(&env, job.dir.as_deref(), &job.probe_dir)
                .await
        }
    };
    Outcome {
        result,
        read_done: true,
    }
}

/// Sends `agent.quota` with the entry. Called with the service's lock held, so a snapshot's
/// `seq` is never newer than an entry it lacks.
fn publish(sessions: &Sessions, view: &AgentQuotaView) {
    let data = serde_json::to_value(view).unwrap_or_default();
    sessions.publish("agent.quota", None, data);
}

/// Starts the service's task: it lists the agents, then takes the messages one at a time, the
/// reads as they end and the changes of the number of browsers, until the sessions are dropped,
/// the browsers' count is gone or the core stops. Starting it again does nothing.
pub(crate) fn spawn(sessions: &Arc<Sessions>, settings: QuotaSettings) {
    let quotas = sessions.quotas();
    let Some(receiver) = quotas
        .receiver
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .take()
    else {
        return;
    };
    let stop = quotas.stop.subscribe();
    tokio::spawn(run(Arc::downgrade(sessions), receiver, stop, settings));
}

async fn run(
    weak: Weak<Sessions>,
    mut receiver: mpsc::UnboundedReceiver<Message>,
    mut stop: watch::Receiver<bool>,
    settings: QuotaSettings,
) {
    let QuotaSettings {
        probe_dir,
        reader_override,
        idle,
        mut browsers,
        #[cfg(feature = "test-hooks")]
        read_starts,
    } = settings;
    let mut reads = Reads {
        tasks: JoinSet::new(),
        started: HashMap::new(),
        probe_dir,
        reader_override,
        #[cfg(feature = "test-hooks")]
        read_starts,
    };
    // Often enough for an agent to be read about `idle` after its last read.
    let mut tick = tokio::time::interval(
        (idle / 10).clamp(Duration::from_millis(50), Duration::from_secs(10)),
    );
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let work = async {
        // The number of browsers as last seen; a read follows each change from none.
        let mut seen = *browsers.borrow_and_update();
        {
            let Some(sessions) = weak.upgrade() else {
                return;
            };
            let quotas = sessions.quotas();
            quotas.reload(&sessions).await;
            if seen > 0 {
                quotas.read_all(Trigger::Start, &mut reads);
            }
        }
        loop {
            tokio::select! {
                // One at a time: a `sessions_changed` is over before the windows sent after it.
                message = receiver.recv() => {
                    let Some(message) = message else { return };
                    let Some(sessions) = weak.upgrade() else { return };
                    let quotas = sessions.quotas();
                    quotas.handle(&sessions, message, &mut reads, seen).await;
                    quotas.enforce(&sessions);
                }
                changed = browsers.changed() => {
                    // The count is gone only when the core stops.
                    if changed.is_err() {
                        return;
                    }
                    let now = *browsers.borrow_and_update();
                    if seen == 0 && now > 0 {
                        let Some(sessions) = weak.upgrade() else { return };
                        sessions.quotas().read_all(Trigger::Connect, &mut reads);
                    }
                    seen = now;
                }
                _ = tick.tick() => {
                    let Some(sessions) = weak.upgrade() else { return };
                    let quotas = sessions.quotas();
                    quotas.enforce(&sessions);
                    quotas.read_busy(&sessions, BUSY_EVERY.min(idle), &mut reads);
                    // Idle reads only while someone looks.
                    if seen > 0 {
                        quotas.read_idle(&sessions, idle, &mut reads);
                    }
                }
                Some(done) = reads.tasks.join_next_with_id() => {
                    let Some(sessions) = weak.upgrade() else { return };
                    let quotas = sessions.quotas();
                    quotas.finish_read(&sessions, done, &mut reads);
                    quotas.enforce(&sessions);
                }
            }
        }
    };
    tokio::select! {
        () = work => {}
        _ = stop.wait_for(|stop| *stop) => {}
    }
    // Aborts the reads in progress: their futures are dropped, their results never taken.
    drop(reads);
}

/// The windows of a turn (I1) merged into `quota`: into the [`MAIN_GROUP`] group, a window of
/// the same id replaced where it is, a new one added at the end of the group. Without that
/// group, a new one goes first; without a quota, it is the only group. `extra` replaces what was
/// known of extra usage when the turn told it.
pub(crate) fn merge_turn(
    quota: Option<Quota>,
    windows: &[QuotaWindow],
    extra: Option<ExtraUsage>,
) -> Quota {
    let mut quota = quota.unwrap_or(Quota {
        groups: Vec::new(),
        extra: None,
    });
    quota.extra = extra.or(quota.extra);
    if windows.is_empty() {
        return quota;
    }
    let index = match quota.groups.iter().position(|g| g.id == MAIN_GROUP) {
        Some(index) => index,
        None => {
            quota.groups.insert(
                0,
                QuotaGroup {
                    id: MAIN_GROUP.to_string(),
                    label: None,
                    title: None,
                    windows: Vec::new(),
                },
            );
            0
        }
    };
    let group = &mut quota.groups[index];
    for window in windows {
        put_window(&mut group.windows, window.clone());
    }
    quota
}

/// `window` in place of the one of the same id, or added at the end.
fn put_window(windows: &mut Vec<QuotaWindow>, window: QuotaWindow) {
    match windows.iter_mut().find(|w| w.id == window.id) {
        Some(old) => *old = window,
        None => windows.push(window),
    }
}

/// A read's `result` merged with the `current` quota: the windows a turn updated after the
/// read `started` (`turn_windows`: (group id, window id) → when) are kept from `current`;
/// everything else is the result's. A kept window replaces the result's window of the same id
/// or goes at the end of its group; the groups the result lacks go first, each with only its
/// kept windows (and `current`'s label and title). Only a turn tells whether extra usage is being
/// used, so that stays too, unless no window of the result is full: the plan can be used again
/// early (a larger plan, a reset given). All of it stays when the result tells nothing.
pub(crate) fn merge_query(
    current: Option<&Quota>,
    result: Quota,
    started: Instant,
    turn_windows: &HashMap<(String, String), Instant>,
) -> Quota {
    let Some(current) = current else {
        return result;
    };
    let mut merged = result;
    let full = merged
        .groups
        .iter()
        .flat_map(|group| &group.windows)
        .any(|w| w.used_bp >= 10_000);
    merged.extra = match (merged.extra, current.extra) {
        (Some(read), Some(known)) => Some(ExtraUsage {
            spending_until: known.spending_until.filter(|_| full),
            ..read
        }),
        (read, known) => read.or(known),
    };
    let mut missing: Vec<QuotaGroup> = Vec::new();
    // In `current`'s order, so the result does not depend on the map's.
    for group in &current.groups {
        let newer: Vec<&QuotaWindow> = group
            .windows
            .iter()
            .filter(|w| {
                turn_windows
                    .get(&(group.id.clone(), w.id.clone()))
                    .is_some_and(|at| *at > started)
            })
            .collect();
        if newer.is_empty() {
            continue;
        }
        match merged.groups.iter_mut().find(|g| g.id == group.id) {
            Some(target) => {
                for window in newer {
                    put_window(&mut target.windows, window.clone());
                }
            }
            None => missing.push(QuotaGroup {
                id: group.id.clone(),
                label: group.label.clone(),
                title: group.title.clone(),
                windows: newer.into_iter().cloned().collect(),
            }),
        }
    }
    merged.groups.splice(0..0, missing);
    merged
}
