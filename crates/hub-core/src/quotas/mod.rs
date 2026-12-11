//! The quota service (DESIGN-17 C3): the latest quota and error of each agent that has a
//! session in the list, kept in memory only (PRD-17 decision 13). Fed by the windows a turn
//! brings (I1) and by reading an agent's quota once (I2); shown by `GET /api/quotas` and sent as
//! `agent.quota` when an entry changes (I3).

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard};

use hub_agent::AgentEnv;
use hub_agent::quota::{MAIN_GROUP, Quota, QuotaGroup, QuotaWindow};
use serde::Serialize;
use tokio::time::Instant;

use crate::clock::Clock;
use crate::log::Log;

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

/// One tracked agent.
struct Entry {
    view: AgentQuotaView,
}

/// What the service holds, behind its lock.
#[derive(Default)]
struct State {
    /// The tracked agents, by id (so a snapshot is in id order).
    entries: BTreeMap<String, Entry>,
}

/// The quota service. Lives in `Sessions` (`Sessions::quotas`).
// The log, the clock and the home folder are used by the next commits' loop.
#[allow(dead_code)]
pub(crate) struct Quotas {
    log: Log,
    clock: Arc<dyn Clock>,
    /// `None` when the home folder cannot be found.
    env: Option<AgentEnv>,
    state: Mutex<State>,
}

impl Quotas {
    pub(crate) fn new(log: Log, clock: Arc<dyn Clock>, env: Option<AgentEnv>) -> Quotas {
        Quotas {
            log,
            clock,
            env,
            state: Mutex::default(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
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
}

/// The windows of a turn (I1) merged into `quota`: into the [`MAIN_GROUP`] group, a window of
/// the same id replaced where it is, a new one added at the end of the group. Without that
/// group, a new one goes first; without a quota, it is the only group.
// Used by the next commit's loop.
#[allow(dead_code)]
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
