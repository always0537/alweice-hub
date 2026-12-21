//! Waiting for a machine a transfer cannot use now (I16). This one only waits for the machine to
//! come back; it never connects it again and tells no one it is stuck (PRD39-S5 does).

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::TransferId;
use crate::machines::MachineId;
use crate::machines::datalink::{DataLinks, LinkError, TransferClient};
use crate::server::Db;

/// How often the machine is asked about again.
const ASK_EVERY: Duration = Duration::from_secs(5);
/// How long a file that keeps breaking off waits, even when its machine looks well (detail 6).
pub(crate) const AFTER_BREAKS: Duration = Duration::from_secs(60);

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

pub(crate) struct Waiter {
    db: Db,
    links: Arc<dyn Links>,
    /// Called once a transfer's `wait` changed.
    on_change: Arc<dyn Fn(&TransferId) + Send + Sync>,
}

impl Waiter {
    pub(crate) fn new(
        db: Db,
        links: Arc<dyn Links>,
        on_change: Arc<dyn Fn(&TransferId) + Send + Sync>,
    ) -> Waiter {
        Waiter {
            db,
            links,
            on_change,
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
        let mut said = self.said(t).await;
        loop {
            // First too: a machine whose link is up while every request to it fails would
            // otherwise be asked, and run again, at once and again.
            tokio::select! {
                _ = cancel.cancelled() => return Err(Cancelled),
                _ = tokio::time::sleep(ASK_EVERY) => {}
            }
            match self.links.client(m).await {
                Ok(client) => return Ok(client),
                Err(e) => self.say(t, &mut said, reason(m, &e)).await,
            }
        }
    }

    /// [`Waiter::until_usable`] for a file that kept breaking off since `since`: it waits as
    /// for the data link, at least [`AFTER_BREAKS`] even when the machine looks well.
    pub(crate) async fn until_usable_after_breaks(
        &self,
        t: &TransferId,
        m: &MachineId,
        cancel: &CancellationToken,
        // When to tell it is stuck counts from here: PRD39-S5 does.
        _since: tokio::time::Instant,
    ) -> Result<TransferClient, Cancelled> {
        let mut said = self.said(t).await;
        self.say(t, &mut said, link_reason(m)).await;
        tokio::select! {
            _ = cancel.cancelled() => return Err(Cancelled),
            _ = tokio::time::sleep(AFTER_BREAKS) => {}
        }
        self.until_usable(t, m, cancel).await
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

#[cfg(test)]
mod tests;
