//! The quota service (DESIGN-17 C3): the latest quota and error of each agent that has a
//! session in the list, kept in memory only (PRD-17 decision 13). Fed by the windows a turn
//! brings (I1) and by reading an agent's quota once (I2); shown by `GET /api/quotas` and sent as
//! `agent.quota` when an entry changes (I3).
//!
//! The sessions talk to it through [`Quotas`] (I5): each call only puts a message in its
//! channel. One task (started by `Sessions::start_quotas`) takes the messages one at a time.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use hub_agent::quota::{MAIN_GROUP, Quota, QuotaGroup, QuotaReader, QuotaWindow};
use hub_agent::{AgentEnv, AgentKind, adapters};
use serde::Serialize;
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

use crate::clock::Clock;
use crate::log::Log;
use crate::sessions::Sessions;

pub(crate) mod api;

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
}

/// JSON: `{"kind":"not_signed_in","hint":"…"}`, `{"kind":"stale"}`, `{"kind":"unavailable","message":"…"}`.
// Built by a later commit's reads.
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum QuotaErrorView {
    NotSignedIn { hint: Option<String> },
    Stale,
    Unavailable { message: String },
}

/// An agent with a session in the list (`Sessions::agents_with_sessions`).
pub(crate) struct QuotaAgent {
    pub id: String,
    pub kind: String,
    /// The agent's folder; `None` for its kind's default folder.
    pub dir: Option<PathBuf>,
}

pub(crate) struct QuotaSettings {
    /// `<data_dir>/quota-probe`, handed to `QuotaReader::read`.
    // Read by a later commit's reads.
    #[allow(dead_code)]
    pub probe_dir: PathBuf,
}

/// What the sessions tell the service (I5).
enum Message {
    /// A turn brought these windows (I1).
    Observe {
        agent_id: String,
        windows: Vec<QuotaWindow>,
    },
    /// A turn of one of the agent's sessions ended (or its CLI ended during one).
    TurnEnded { agent_id: String },
    /// A session was put in the list or taken off it.
    SessionsChanged,
}

/// One tracked agent.
// The kind, reader and folder are read by a later commit's reads; `last_at` by PRD17-S3b's
// idle rule.
#[allow(dead_code)]
struct Entry {
    view: AgentQuotaView,
    kind: &'static dyn AgentKind,
    reader: &'static dyn QuotaReader,
    dir: Option<PathBuf>,
    /// When a read last started or a turn last brought windows.
    last_at: Option<Instant>,
    /// When a turn last brought each window: (group id, window id) → when.
    turn_windows: HashMap<(String, String), Instant>,
}

/// What the service holds, behind its lock.
#[derive(Default)]
struct State {
    /// The tracked agents, by id (so a snapshot is in id order).
    entries: BTreeMap<String, Entry>,
}

/// The quota service. Lives in `Sessions` (`Sessions::quotas`); its task holds the sessions
/// weakly and ends once they are dropped, or at [`Quotas::shutdown`].
pub(crate) struct Quotas {
    log: Log,
    clock: Arc<dyn Clock>,
    /// `None` when the home folder cannot be found.
    // Read by a later commit's reads.
    #[allow(dead_code)]
    env: Option<AgentEnv>,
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

impl Quotas {
    pub(crate) fn new(log: Log, clock: Arc<dyn Clock>, env: Option<AgentEnv>) -> Quotas {
        let (sender, receiver) = mpsc::unbounded_channel();
        Quotas {
            log,
            clock,
            env,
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

    /// A turn of one of the agent's sessions brought these windows (I1).
    pub(crate) fn observe(&self, agent_id: &str, windows: Vec<QuotaWindow>) {
        self.send(Message::Observe {
            agent_id: agent_id.to_string(),
            windows,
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

    /// Stops the task (the core stops).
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

    async fn handle(&self, sessions: &Sessions, message: Message) {
        match message {
            Message::SessionsChanged => self.reload(sessions).await,
            Message::Observe { agent_id, windows } => {
                self.take_windows(sessions, &agent_id, &windows)
            }
            Message::TurnEnded { agent_id } => self.note_turn_end(&agent_id),
        }
    }

    /// Tracks the agents with a session in the list: a new one gets an empty entry, the entry
    /// of one that has none any more goes (no message: the browsers follow the session list).
    /// An agent of a kind this version lacks, or with no quota, is not tracked.
    async fn reload(&self, sessions: &Sessions) {
        let agents = match sessions.agents_with_sessions().await {
            Ok(agents) => agents,
            Err(e) => {
                self.log
                    .error(&format!("Couldn't list the agents for their quotas: {e}"));
                return;
            }
        };
        let mut state = self.lock();
        let ids: HashSet<&str> = agents.iter().map(|a| a.id.as_str()).collect();
        state.entries.retain(|id, _| ids.contains(id.as_str()));
        for agent in agents {
            if state.entries.contains_key(&agent.id) {
                continue;
            }
            let Some(kind) = adapters::find(&agent.kind) else {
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
                },
                kind,
                reader,
                dir: agent.dir,
                last_at: None,
                turn_windows: HashMap::new(),
            };
            state.entries.insert(agent.id, entry);
        }
    }

    /// Merges a turn's windows into the agent's quota (not logged).
    fn take_windows(&self, sessions: &Sessions, agent_id: &str, windows: &[QuotaWindow]) {
        if windows.is_empty() {
            return;
        }
        let mut state = self.lock();
        let Some(entry) = state.entries.get_mut(agent_id) else {
            return;
        };
        let before = entry.view.clone();
        let now = Instant::now();
        entry.view.quota = Some(merge_turn(entry.view.quota.take(), windows));
        for window in windows {
            entry
                .turn_windows
                .insert((MAIN_GROUP.to_string(), window.id.clone()), now);
        }
        entry.last_at = Some(now);
        entry.view.updated_at = Some(self.clock.now());
        entry.view.error = None;
        if entry.view != before {
            publish(sessions, &entry.view);
        }
    }

    /// Nothing happens at the end of a turn yet (PRD17-S3b); tests see that it came.
    fn note_turn_end(&self, _agent_id: &str) {
        #[cfg(test)]
        self.turn_ends
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(_agent_id.to_string());
    }
}

/// Sends `agent.quota` with the entry. Called with the service's lock held, so a snapshot's
/// `seq` is never newer than an entry it lacks.
fn publish(sessions: &Sessions, view: &AgentQuotaView) {
    let data = serde_json::to_value(view).unwrap_or_default();
    sessions.publish("agent.quota", None, data);
}

/// Starts the service's task: it lists the agents, then takes the messages one at a time
/// until the sessions are dropped or the core stops. Starting it again does nothing.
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
    _settings: QuotaSettings,
) {
    let work = async {
        {
            let Some(sessions) = weak.upgrade() else {
                return;
            };
            sessions.quotas().reload(&sessions).await;
        }
        // One at a time: a `sessions_changed` is over before the windows sent after it.
        while let Some(message) = receiver.recv().await {
            let Some(sessions) = weak.upgrade() else {
                return;
            };
            sessions.quotas().handle(&sessions, message).await;
        }
    };
    tokio::select! {
        () = work => {}
        _ = stop.wait_for(|stop| *stop) => {}
    }
}

/// The windows of a turn (I1) merged into `quota`: into the [`MAIN_GROUP`] group, a window of
/// the same id replaced where it is, a new one added at the end of the group. Without that
/// group, a new one goes first; without a quota, it is the only group.
pub(crate) fn merge_turn(quota: Option<Quota>, windows: &[QuotaWindow]) -> Quota {
    let mut quota = quota.unwrap_or(Quota { groups: Vec::new() });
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
/// kept windows (and `current`'s label and title).
// Used by a later commit's reads.
#[allow(dead_code)]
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
