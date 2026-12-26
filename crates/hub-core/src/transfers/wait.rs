//! Waiting for a machine a transfer cannot use now (I16): why it cannot, kept in the
//! transfer's `wait`; an offline machine connected again once a minute, a data link that will
//! not open opened again once a minute; a machine that updates or is incompatible left alone.
//! After an hour it tells once that the transfer is stuck and stops connecting, but still waits.
//! Nothing of this runs while no transfer waits (PRD-33 decision 16).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use serde_json::{Value, json};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::TransferId;
use crate::machines::datalink::{DataLinks, LinkError, Older, TransferClient};
use crate::machines::{MachineId, Machines, Reason, Route};
use crate::server::Db;

/// How often the machine is asked about again.
const ASK_EVERY: Duration = Duration::from_secs(5);
/// How often a machine is connected, or its data link opened, again.
const TRY_EVERY: Duration = Duration::from_secs(60);
/// How long a wait goes before it tells the transfer is stuck and stops trying.
const STUCK_AFTER: Duration = Duration::from_secs(60 * 60);
/// How long a file that keeps breaking off waits, even when its machine looks well (detail 6).
pub(crate) const AFTER_BREAKS: Duration = TRY_EVERY;

/// The transfer was cancelled while it waited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Cancelled;

/// A transfer's `wait` while machine `m` cannot be used for `e`.
pub(crate) fn reason(m: &MachineId, e: &LinkError) -> Value {
    let (machine, why, need) = match e {
        LinkError::MachineOffline => (m.as_str(), "offline", None),
        LinkError::Updating => (m.as_str(), "updating", None),
        LinkError::Tunnel(_) => (m.as_str(), "link", None),
        LinkError::Incompatible { need, older } => (older.as_str(), "incompatible", Some(need)),
    };
    json!({"machine": machine, "why": why, "need": need})
}

/// A transfer's `wait` while a file to or from machine `m` keeps breaking off (detail 6).
pub(crate) fn link_reason(m: &MachineId) -> Value {
    json!({"machine": m, "why": "link", "need": null})
}

/// Why a machine cannot be used, as known without opening its data link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Why {
    Offline,
    /// Offline for a reason connecting again cannot mend (DESIGN-39 detail 26): its sign-in
    /// was refused or its host key changed. Trying once a minute could get this machine's
    /// address banned at the remote.
    OfflineUntilConnected,
    Updating,
    /// `need` is the version the older Hub needs, `older` which Hub that is.
    Incompatible {
        need: String,
        older: Older,
    },
}

impl From<Why> for LinkError {
    fn from(w: Why) -> LinkError {
        match w {
            Why::Offline | Why::OfflineUntilConnected => LinkError::MachineOffline,
            Why::Updating => LinkError::Updating,
            Why::Incompatible { need, older } => LinkError::Incompatible { need, older },
        }
    }
}

/// The [`Why`] of a machine offline for `reason`.
fn offline_for(reason: Option<Reason>) -> Why {
    match reason {
        Some(Reason::AuthFailed | Reason::HostKeyChanged | Reason::Unofficial) => {
            Why::OfflineUntilConnected
        }
        _ => Why::Offline,
    }
}

/// Where a machine's [`TransferClient`] comes from.
#[async_trait]
pub(crate) trait Links: Send + Sync {
    async fn client(&self, m: &MachineId) -> Result<TransferClient, LinkError>;
}

#[async_trait]
impl Links for DataLinks {
    async fn client(&self, m: &MachineId) -> Result<TransferClient, LinkError> {
        DataLinks::client(self, m).await
    }
}

/// What a wait asks of the machines.
#[async_trait]
pub(crate) trait Probe: Links {
    /// Why `m` cannot be used, read without opening the data link: updating, offline or
    /// incompatible (with what `wait` says then), or `None` when it is connected and compatible.
    async fn reason(&self, m: &MachineId) -> Option<Why>;
    /// Connects an offline machine (`Machines::connect`).
    async fn connect(&self, m: &MachineId);
}

/// The machines themselves.
pub(crate) struct MachineProbe {
    pub datalinks: DataLinks,
    pub machines: Machines,
}

#[async_trait]
impl Links for MachineProbe {
    async fn client(&self, m: &MachineId) -> Result<TransferClient, LinkError> {
        self.datalinks.client(m).await
    }
}

#[async_trait]
impl Probe for MachineProbe {
    async fn reason(&self, m: &MachineId) -> Option<Why> {
        // Updating first: a machine that updates must not count as one whose link is down.
        if self.machines.is_updating(m) {
            return Some(Why::Updating);
        }
        match self.machines.route(m) {
            Route::Up { .. } => None,
            Route::Offline => Some(offline_for(self.machines.get(m).and_then(|v| v.reason))),
            Route::Incompatible => {
                let (need, older) = self.datalinks.incompatible(m);
                Some(Why::Incompatible { need, older })
            }
        }
    }

    async fn connect(&self, m: &MachineId) {
        // Its own task: a wait cancelled meanwhile must not leave the machine `connecting`,
        // which only the end of the steps changes.
        let (machines, m) = (self.machines.clone(), m.clone());
        let _ = tokio::spawn(async move { machines.connect(&m).await }).await;
    }
}

pub(crate) struct Waiter {
    db: Db,
    probe: Arc<dyn Probe>,
    /// Called once a transfer's `wait` changed.
    on_change: Arc<dyn Fn(&TransferId) + Send + Sync>,
    /// Called once a transfer waited an hour.
    on_stuck: Arc<dyn Fn(&TransferId) + Send + Sync>,
    /// Per transfer, the start of the waits after breaks it was told stuck for: the waits of
    /// one file that keeps breaking off tell it once.
    told: Mutex<HashMap<TransferId, Instant>>,
    /// Per machine, when it was last connected again, by whichever wait: a machine several
    /// transfers wait for is still connected at most once a minute.
    connected: Mutex<HashMap<MachineId, Instant>>,
}

impl Waiter {
    pub(crate) fn new(
        db: Db,
        probe: Arc<dyn Probe>,
        on_change: Arc<dyn Fn(&TransferId) + Send + Sync>,
        on_stuck: Arc<dyn Fn(&TransferId) + Send + Sync>,
    ) -> Waiter {
        Waiter {
            db,
            probe,
            on_change,
            on_stuck,
            told: Mutex::default(),
            connected: Mutex::default(),
        }
    }

    /// Waits until machine `m` can be used (`Ok`), or the transfer is cancelled (`Err`),
    /// keeping why in the transfer's `wait`.
    pub(crate) async fn until_usable(
        &self,
        t: &TransferId,
        m: &MachineId,
        cancel: &CancellationToken,
    ) -> Result<TransferClient, Cancelled> {
        self.wait_with(t, m, cancel, None).await
    }

    /// [`Waiter::until_usable`] for a file that kept breaking off since `since`: it waits as
    /// for the data link, at least [`AFTER_BREAKS`] even when the machine looks well, and the
    /// hour counts from `since`.
    pub(crate) async fn until_usable_after_breaks(
        &self,
        t: &TransferId,
        m: &MachineId,
        cancel: &CancellationToken,
        since: Instant,
    ) -> Result<TransferClient, Cancelled> {
        self.wait_with(t, m, cancel, Some(since)).await
    }

    async fn wait_with(
        &self,
        t: &TransferId,
        m: &MachineId,
        cancel: &CancellationToken,
        broke: Option<Instant>,
    ) -> Result<TransferClient, Cancelled> {
        let entered = Instant::now();
        let mut said = self.said(t).await;
        let start = broke.unwrap_or(entered);
        let mut stuck = false;
        let mut last_try = None;
        let mut before = None;
        if let Some(since) = broke {
            stuck = entered - since >= STUCK_AFTER && self.told_for(t) == Some(since);
            last_try = Some(entered);
            before = Some(Seen::Link);
            self.say(t, &mut said, link_reason(m)).await;
        }
        loop {
            let now = Instant::now();
            // Before trying: the try an hour in would be one too many.
            if !stuck && now - start >= STUCK_AFTER {
                stuck = true;
                if let Some(since) = broke {
                    self.told_lock().insert(t.clone(), since);
                }
                (self.on_stuck)(t);
            }
            let why = tokio::select! {
                _ = cancel.cancelled() => return Err(Cancelled),
                why = self.probe.reason(m) => why,
            };
            let seen = match why {
                None => {
                    let due = before != Some(Seen::Link)
                        || (!stuck && last_try.is_none_or(|l| now - l >= TRY_EVERY));
                    // Not at once: a machine whose link is up while every request to it fails
                    // would otherwise send the transfer back and forth with no pause.
                    if due && now - entered >= ASK_EVERY {
                        last_try = Some(now);
                        tokio::select! {
                            _ = cancel.cancelled() => return Err(Cancelled),
                            got = self.probe.client(m) => {
                                if let Ok(client) = got {
                                    return Ok(client);
                                }
                            }
                        }
                    }
                    Seen::Link
                }
                Some(Why::Offline) => {
                    if !stuck && self.connect_due(m, now) {
                        tokio::select! {
                            _ = cancel.cancelled() => return Err(Cancelled),
                            _ = self.probe.connect(m) => {}
                        }
                    }
                    Seen::Why(Why::Offline)
                }
                Some(why) => Seen::Why(why),
            };
            let text = match &seen {
                Seen::Link => link_reason(m),
                Seen::Why(why) => reason(m, &why.clone().into()),
            };
            self.say(t, &mut said, text).await;
            before = Some(seen);
            tokio::select! {
                _ = cancel.cancelled() => return Err(Cancelled),
                _ = tokio::time::sleep_until(now + ASK_EVERY) => {}
            }
        }
    }

    /// Whether machine `m` is to be connected again at `now`; if so, notes it was.
    fn connect_due(&self, m: &MachineId, now: Instant) -> bool {
        let mut connected = self.connected.lock().unwrap_or_else(|p| p.into_inner());
        if connected.get(m).is_some_and(|l| now - *l < TRY_EVERY) {
            return false;
        }
        connected.insert(m.clone(), now);
        true
    }

    fn told_lock(&self) -> std::sync::MutexGuard<'_, HashMap<TransferId, Instant>> {
        self.told.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn told_for(&self, t: &TransferId) -> Option<Instant> {
        self.told_lock().get(t).copied()
    }

    /// The transfer's `wait` now.
    async fn said(&self, t: &TransferId) -> Option<Value> {
        let t = t.clone();
        let raw: Option<String> = self
            .db
            .call(move |c| {
                c.query_row("SELECT wait FROM transfers WHERE id = ?1", [t], |r| {
                    r.get(0)
                })
            })
            .await
            .ok()
            .flatten();
        raw.and_then(|w| serde_json::from_str(&w).ok())
    }

    /// Writes `now` as the transfer's `wait` when it is not what was said last.
    async fn say(&self, t: &TransferId, said: &mut Option<Value>, now: Value) {
        if said.as_ref() == Some(&now) {
            return;
        }
        let (id, text) = (t.clone(), now.to_string());
        let written = self
            .db
            .call(move |c| {
                c.execute(
                    "UPDATE transfers SET wait = ?2 WHERE id = ?1",
                    rusqlite::params![id, text],
                )
            })
            .await;
        if written.is_ok() {
            *said = Some(now);
            (self.on_change)(t);
        }
    }
}

/// What one look at the machine found.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Seen {
    Why(Why),
    /// Connected and compatible, but its data link did not open, or was not tried yet.
    Link,
}

#[cfg(test)]
mod tests;
