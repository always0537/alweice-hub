use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, SystemTime};

use hub_agent_base::quota::{
    BoxFuture, ExtraUsage, MAIN_GROUP, Quota, QuotaError, QuotaGroup, QuotaReader, QuotaWindow,
};
use hub_agent_base::{AgentEnv, AgentKind, Kinds, Status, dir_path};
use serde::Serialize;
use tokio::sync::{mpsc, watch};
use tokio::task::{AbortHandle, JoinError, JoinSet};
use tokio::time::{Instant, MissedTickBehavior};

use self::pause::{Pause, pause_at};
use crate::sessions::{QuotaStop, Sessions};
use hub_base::clock::Clock;
use hub_base::log::Log;

pub(crate) mod api;
pub(crate) mod pause;
#[cfg(feature = "test-hooks")]
pub(crate) mod script;

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentQuotaView {
    pub agent_id: String,
    pub quota: Option<Quota>,
    pub updated_at: Option<i64>,
    pub error: Option<QuotaErrorView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paused: Option<Pause>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum QuotaErrorView {
    NotSignedIn { hint: Option<String> },
    Stale,
    Unavailable { message: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Trigger {
    Idle,
    Turn,
    Connect,
    Start,
    New,
    SignIn,
    Busy,
    Return,
}

impl Trigger {
    fn name(self) -> &'static str {
        match self {
            Trigger::Idle => "idle",
            Trigger::Turn => "turn",
            Trigger::Connect => "connect",
            Trigger::Start => "start",
            Trigger::New => "new",
            Trigger::SignIn => "sign_in",
            Trigger::Busy => "busy",
            Trigger::Return => "return",
        }
    }
}

pub type ReadOverride =
    Arc<dyn Fn(String) -> BoxFuture<'static, Result<Quota, QuotaError>> + Send + Sync>;

pub const IDLE_EVERY: Duration = Duration::from_secs(15 * 60);

/// A turn may run for long without telling how much is used.
pub(crate) const BUSY_EVERY: Duration = Duration::from_secs(2 * 60);

#[cfg(feature = "test-hooks")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadStart {
    pub agent_id: String,
    pub trigger: &'static str,
    pub at: std::time::Instant,
}

#[cfg(feature = "test-hooks")]
pub type ReadStarts = Arc<Mutex<Vec<ReadStart>>>;

const READ_WAIT: Duration = Duration::from_secs(30);

const LONGEST_WAIT: u64 = 365 * 24 * 60 * 60;

pub(crate) struct QuotaSettings {
    pub probe_dir: PathBuf,
    pub reader_override: Option<ReadOverride>,
    pub idle: Duration,
    pub browsers: watch::Receiver<usize>,
    #[cfg(feature = "test-hooks")]
    pub read_starts: Option<ReadStarts>,
}

pub(crate) struct QuotaAgent {
    pub id: String,
    pub kind: String,
    pub dir: Option<PathBuf>,
}

enum Message {
    Observe {
        agent_id: String,
        windows: Vec<QuotaWindow>,
        extra: Option<ExtraUsage>,
        started: Instant,
    },
    TurnEnded {
        agent_id: String,
    },
    SessionsChanged,
    Read {
        agent_id: String,
        trigger: Trigger,
    },
    AccountChanged {
        agent_id: String,
        at: Instant,
    },
}

struct Entry {
    view: AgentQuotaView,
    kind: &'static dyn AgentKind,
    reader: &'static dyn QuotaReader,
    dir: Option<PathBuf>,
    last_at: Option<Instant>,
    retry_until: Option<Instant>,
    turn_windows: HashMap<(String, String), Instant>,
    reading: Option<u64>,
    again: Option<Trigger>,
    hold: Option<Option<SystemTime>>,
    allowed_until: Option<i64>,
}

impl Entry {
    fn update_pause(&mut self, until_read: Option<&PausedUntilRead>, now: i64) {
        let quota = self.view.quota.as_ref();
        let read = || quota.and_then(|quota| pause_at(quota, self.allowed_until, now));
        self.view.paused = until_read.and_then(|paused| paused.at(now)).or_else(read);
    }
}

struct PausedUntilRead {
    until: i64,
    asked: bool,
    tried: watch::Sender<bool>,
}

impl PausedUntilRead {
    fn at(&self, now: i64) -> Option<Pause> {
        (self.until > now).then_some(Pause {
            until: self.until,
            spending: false,
        })
    }
}

#[derive(Default)]
struct State {
    entries: BTreeMap<String, Entry>,
    reads: u64,
    account_changes: HashMap<String, Instant>,
    until_read: HashMap<String, PausedUntilRead>,
}

impl State {
    fn could_not_read(&self, agent_id: &str) {
        if let Some(paused) = self.until_read.get(agent_id) {
            paused.tried.send_replace(true);
        }
    }
}

pub(crate) struct Quotas {
    log: Log,
    clock: Arc<dyn Clock>,
    env: Option<AgentEnv>,
    kinds: Kinds,
    state: Mutex<State>,
    sender: mpsc::UnboundedSender<Message>,
    receiver: Mutex<Option<mpsc::UnboundedReceiver<Message>>>,
    stop: watch::Sender<bool>,
    #[cfg(test)]
    turn_ends: Mutex<Vec<String>>,
}

struct Reads {
    tasks: JoinSet<Outcome>,
    started: HashMap<tokio::task::Id, Started>,
    probe_dir: PathBuf,
    reader_override: Option<ReadOverride>,
    #[cfg(feature = "test-hooks")]
    read_starts: Option<ReadStarts>,
}

struct Started {
    agent_id: String,
    number: u64,
    trigger: Trigger,
    at: Instant,
    task: AbortHandle,
}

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

    fn send(&self, message: Message) {
        let _ = self.sender.send(message);
    }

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

    pub(crate) fn paused(&self, agent_id: &str) -> Option<Pause> {
        let state = self.lock();
        let now = self.clock.now();
        if let Some(paused) = state.until_read.get(agent_id).and_then(|one| one.at(now)) {
            return Some(paused);
        }
        let paused = state.entries.get(agent_id)?.view.paused;
        paused.filter(|pause| pause.until > now)
    }

    pub(crate) fn extra_until(&self, agent_id: &str) -> Option<i64> {
        if let Some(paused) = self.paused(agent_id) {
            return Some(paused.until);
        }
        self.lock().entries.get(agent_id)?.allowed_until
    }

    pub(crate) fn pause_until_read(&self, sessions: &Sessions, agent_id: &str, until: i64) {
        let now = self.clock.now();
        if until <= now {
            return;
        }
        let mut state = self.lock();
        let State {
            entries,
            until_read,
            ..
        } = &mut *state;
        let paused = until_read
            .entry(agent_id.to_string())
            .or_insert_with(|| PausedUntilRead {
                until,
                asked: false,
                tried: watch::Sender::new(false),
            });
        paused.until = paused.until.max(until);
        if let Some(entry) = entries.get_mut(agent_id) {
            entry.update_pause(Some(paused), now);
            publish(sessions, &entry.view);
        }
    }

    pub(crate) async fn read_before_going_on(&self, agent_id: &str) {
        let mut tried = {
            let mut state = self.lock();
            let now = self.clock.now();
            let paused = state.until_read.get_mut(agent_id);
            let Some(paused) = paused.filter(|paused| paused.at(now).is_some()) else {
                return;
            };
            if !std::mem::replace(&mut paused.asked, true) {
                self.read_now(agent_id, Trigger::Return);
            }
            paused.tried.subscribe()
        };
        let _ = tokio::time::timeout(READ_WAIT, tried.wait_for(|tried| *tried)).await;
    }

    pub(crate) fn allow_extra(&self, sessions: &Sessions, agent_id: &str) -> bool {
        let mut state = self.lock();
        let State {
            entries,
            until_read,
            ..
        } = &mut *state;
        let Some(entry) = entries.get_mut(agent_id) else {
            return false;
        };
        let Some(pause) = entry.view.paused else {
            return false;
        };
        entry.allowed_until = Some(pause.until);
        until_read.remove(agent_id);
        entry.update_pause(None, self.clock.now());
        publish(sessions, &entry.view);
        true
    }

    fn enforce(&self, sessions: &Sessions) {
        let now = self.clock.now();
        let mut paused = Vec::new();
        {
            let mut state = self.lock();
            let State {
                entries,
                until_read,
                ..
            } = &mut *state;
            for (id, entry) in entries {
                let before = entry.view.paused;
                entry.update_pause(until_read.get(id), now);
                if entry.view.paused != before {
                    publish(sessions, &entry.view);
                }
                if let Some(pause) = entry.view.paused {
                    paused.push((id.clone(), pause));
                }
            }
        }
        for (id, pause) in paused {
            let stop = QuotaStop {
                reason: stop_reason(pause),
                until: pause.until,
            };
            let stopped = sessions.stop_work(&id, stop);
            if stopped > 0 {
                self.log.info(&format!(
                    "Stopped {stopped} sessions of agent {id}: {}",
                    stop.reason
                ));
            }
        }
    }

    pub(crate) fn account_changed(&self, agent_id: &str) {
        self.send(Message::AccountChanged {
            agent_id: agent_id.to_string(),
            at: Instant::now(),
        });
    }

    pub(crate) fn turn_ended(&self, agent_id: &str) {
        self.send(Message::TurnEnded {
            agent_id: agent_id.to_string(),
        });
    }

    pub(crate) fn sessions_changed(&self) {
        self.send(Message::SessionsChanged);
    }

    pub(crate) fn read_now(&self, agent_id: &str, trigger: Trigger) {
        self.send(Message::Read {
            agent_id: agent_id.to_string(),
            trigger,
        });
    }

    pub(crate) fn shutdown(&self) {
        self.stop.send_replace(true);
    }

    #[cfg(test)]
    pub(crate) fn turn_ends(&self) -> Vec<String> {
        self.turn_ends
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    pub(crate) fn snapshot(&self, seq_now: impl Fn() -> u64) -> (u64, Vec<AgentQuotaView>) {
        let state = self.lock();
        let seq = seq_now();
        (
            seq,
            state.entries.values().map(|e| e.view.clone()).collect(),
        )
    }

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

    fn change_account(&self, sessions: &Sessions, agent_id: &str, at: Instant, reads: &mut Reads) {
        {
            let mut state = self.lock();
            state.account_changes.insert(agent_id.to_string(), at);
            state.until_read.remove(agent_id);
            let Some(entry) = state.entries.get_mut(agent_id) else {
                return;
            };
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
            if !sessions.turn_running(&id) {
                self.start_read(&id, Trigger::Idle, reads);
            }
        }
    }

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

    fn read_all(&self, trigger: Trigger, reads: &mut Reads) {
        let ids: Vec<String> = self.lock().entries.keys().cloned().collect();
        for id in ids {
            self.start_read(&id, trigger, reads);
        }
    }

    async fn reload(&self, sessions: &Sessions) -> Vec<String> {
        let agents = match sessions.agents_with_sessions().await {
            Ok(agents) => agents,
            Err(e) => {
                self.log
                    .error(&format!("Couldn't list the agents for their quotas: {e}"));
                return Vec::new();
            }
        };
        let now = self.clock.now();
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
            let mut entry = Entry {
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
            entry.update_pause(state.until_read.get(&agent.id), now);
            if entry.view.paused.is_some() {
                publish(sessions, &entry.view);
            }
            new.push(agent.id.clone());
            state.entries.insert(agent.id, entry);
        }
        new
    }

    /// A CLI started before the agent's account changed still uses the old account.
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
        let State {
            entries,
            until_read,
            ..
        } = &mut *state;
        let Some(entry) = entries.get_mut(agent_id) else {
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
        entry.update_pause(until_read.get(agent_id), self.clock.now());
        if entry.view != before {
            publish(sessions, &entry.view);
        }
    }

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

    fn start_read(&self, agent_id: &str, trigger: Trigger, reads: &mut Reads) {
        let mut state = self.lock();
        let number = state.reads + 1;
        let Some(entry) = state.entries.get_mut(agent_id) else {
            state.could_not_read(agent_id);
            return;
        };
        if entry.reading.is_some() {
            entry.again = Some(trigger);
            return;
        }
        if let Some(held) = entry.hold {
            if self.sign_in_time(entry.reader) == held {
                state.could_not_read(agent_id);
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
            let again = entry.again.take();
            let is_read = result.as_ref().is_some_and(|done| done.result.is_ok());
            match result {
                Some(result) => self.take_result(sessions, entry, &read, result),
                None => self.log.error(&format!(
                    "Reading the quota of agent {} failed: the read panicked",
                    read.agent_id
                )),
            }
            if is_read {
                state.until_read.remove(&read.agent_id);
            } else if again.is_none() {
                state.could_not_read(&read.agent_id);
            }
            again
        };
        if let Some(trigger) = again {
            self.start_read(&read.agent_id, trigger, reads);
        }
    }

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
                entry.update_pause(None, self.clock.now());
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
                    // An `Instant` cannot hold any number of seconds.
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

    fn sign_in_time(&self, reader: &dyn QuotaReader) -> Option<SystemTime> {
        let file = reader.sign_in_file(&self.env.as_ref()?.home)?;
        std::fs::metadata(file).and_then(|m| m.modified()).ok()
    }

    fn sign_in_hint(&self, entry: &Entry) -> Option<String> {
        let env = self.env.as_ref()?;
        let dir = dir_path(entry.kind, &env.home, entry.dir.as_deref());
        entry
            .kind
            .hint(Status::NotSignedIn, &dir, entry.dir.is_none())
    }
}

fn stop_reason(pause: Pause) -> &'static str {
    if pause.spending {
        "stopped, as it began to use extra usage"
    } else {
        "stopped before it uses extra usage"
    }
}

struct Outcome {
    result: Result<Quota, QuotaError>,
    read_done: bool,
}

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
    let status = tokio::task::spawn_blocking(move || {
        hub_agent_base::status(kind, &looked_at, dir.as_deref())
    })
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

fn publish(sessions: &Sessions, view: &AgentQuotaView) {
    let data = serde_json::to_value(view).unwrap_or_default();
    sessions.publish("agent.quota", None, data);
}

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
    let mut tick = tokio::time::interval(
        (idle / 10).clamp(Duration::from_millis(50), Duration::from_secs(10)),
    );
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let work = async {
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
                message = receiver.recv() => {
                    let Some(message) = message else { return };
                    let Some(sessions) = weak.upgrade() else { return };
                    let quotas = sessions.quotas();
                    quotas.handle(&sessions, message, &mut reads, seen).await;
                    quotas.enforce(&sessions);
                }
                changed = browsers.changed() => {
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
    drop(reads);
}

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

fn put_window(windows: &mut Vec<QuotaWindow>, window: QuotaWindow) {
    match windows.iter_mut().find(|w| w.id == window.id) {
        Some(old) => *old = window,
        None => windows.push(window),
    }
}

/// Only a turn tells whether extra usage is being used, a read does not. The plan can be used
/// again early (a larger plan, a reset given): then no window of the result is full.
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
