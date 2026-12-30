use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use hub_base::Db;
use hub_machines::machines::datalink::{DataLinks, LinkError, Older, TransferClient};
use hub_machines::machines::{MachineId, Machines, Reason, Route};
use serde_json::{Value, json};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::TransferId;

const ASK_EVERY: Duration = Duration::from_secs(5);
const TRY_EVERY: Duration = Duration::from_secs(60);
const STUCK_AFTER: Duration = Duration::from_secs(60 * 60);
pub(crate) const AFTER_BREAKS: Duration = TRY_EVERY;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Cancelled;

pub(crate) fn reason(m: &MachineId, e: &LinkError) -> Value {
    let (machine, why, need) = match e {
        LinkError::MachineOffline => (m.as_str(), "offline", None),
        LinkError::Updating => (m.as_str(), "updating", None),
        LinkError::Tunnel(_) => (m.as_str(), "link", None),
        LinkError::Incompatible { need, older } => (older.as_str(), "incompatible", Some(need)),
    };
    json!({"machine": machine, "why": why, "need": need})
}

pub(crate) fn link_reason(m: &MachineId) -> Value {
    json!({"machine": m, "why": "link", "need": null})
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Why {
    Offline,
    /// Its sign-in was refused or its host key changed. Trying once a minute could get this
    /// machine's address banned at the remote.
    OfflineUntilConnected,
    Updating,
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

fn offline_for(reason: Option<Reason>) -> Why {
    match reason {
        Some(Reason::AuthFailed | Reason::HostKeyChanged | Reason::Unofficial) => {
            Why::OfflineUntilConnected
        }
        _ => Why::Offline,
    }
}

#[async_trait]
pub trait Links: Send + Sync {
    async fn client(&self, m: &MachineId) -> Result<TransferClient, LinkError>;
}

#[async_trait]
impl Links for DataLinks {
    async fn client(&self, m: &MachineId) -> Result<TransferClient, LinkError> {
        DataLinks::client(self, m).await
    }
}

#[async_trait]
pub trait Probe: Links {
    async fn reason(&self, m: &MachineId) -> Option<Why>;
    async fn connect(&self, m: &MachineId);
}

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
        let (machines, m) = (self.machines.clone(), m.clone());
        let _ = tokio::spawn(async move { machines.connect(&m).await }).await;
    }
}

pub struct Waiter {
    db: Db,
    probe: Arc<dyn Probe>,
    on_change: Arc<dyn Fn(&TransferId) + Send + Sync>,
    on_stuck: Arc<dyn Fn(&TransferId) + Send + Sync>,
    told: Mutex<HashMap<TransferId, Instant>>,
    connected: Mutex<HashMap<MachineId, Instant>>,
}

impl Waiter {
    pub fn new(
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

    pub(crate) async fn until_usable(
        &self,
        t: &TransferId,
        m: &MachineId,
        cancel: &CancellationToken,
    ) -> Result<TransferClient, Cancelled> {
        self.wait_with(t, m, cancel, None).await
    }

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

#[derive(Debug, Clone, PartialEq, Eq)]
enum Seen {
    Why(Why),
    Link,
}

#[cfg(test)]
mod tests;
