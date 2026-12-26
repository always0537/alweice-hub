//! Each connected machine's session list, kept in `machines.sessions_cache` so the forwarding
//! can answer `GET api/sessions` while the machine is offline (DESIGN-33 I4). It is read when
//! the machine connects and again after the remote's list changes; a burst of changes is one
//! read at most every [`EVERY`].

use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use rusqlite::OptionalExtension;
use serde::Deserialize;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

use super::{MachineId, Machines, Route};

#[cfg(test)]
mod tests;

/// At most one read of a machine's list in this time.
pub const EVERY: Duration = Duration::from_secs(2);

/// How long one read may take.
const READ_TIMEOUT: Duration = Duration::from_secs(10);

/// Whether a remote event of `kind` changes its session list. The streamed ones (`session.text`
/// and the like) do not.
pub(crate) fn changes_the_list(kind: &str) -> bool {
    matches!(
        kind,
        "session.added" | "session.removed" | "session.updated" | "session.state"
    )
}

/// Runs `read` once per [`Coalesced::poke`], but never again within `every` of the last start:
/// the pokes meanwhile become one more read once that time is up. Ends with the value.
pub(crate) struct Coalesced {
    wake: Arc<Notify>,
    task: JoinHandle<()>,
}

impl Coalesced {
    pub(crate) fn spawn<F, Fut>(every: Duration, read: F) -> Coalesced
    where
        F: Fn() -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let wake = Arc::new(Notify::new());
        let woken = wake.clone();
        let task = tokio::spawn(async move {
            loop {
                woken.notified().await;
                read().await;
                tokio::time::sleep(every).await;
            }
        });
        Coalesced { wake, task }
    }

    pub(crate) fn poke(&self) {
        self.wake.notify_one();
    }
}

impl Drop for Coalesced {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Whose each session of a machine's list is.
#[derive(Deserialize)]
struct Owners {
    sessions: Vec<Owned>,
}

#[derive(Deserialize)]
struct Owned {
    id: String,
    owner: Option<String>,
}

/// A session of a machine's list, as far as `list_sessions` needs it.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct KnownSession {
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) agent_name: String,
    pub(crate) cwd: String,
    pub(crate) updated_at: i64,
    /// `None` once it ended.
    pub(crate) owner: Option<String>,
}

#[derive(Deserialize)]
struct Known {
    sessions: Vec<KnownSession>,
}

impl Machines {
    /// The machine's `GET /api/sessions` as last read; `None` before the first read.
    pub(crate) async fn session_cache(&self, id: &MachineId) -> Option<String> {
        let row_id = id.clone();
        let read = self
            .inner
            .db
            .call(move |conn| {
                conn.query_row(
                    "SELECT sessions_cache FROM machines WHERE id = ?1",
                    [row_id],
                    |r| r.get(0),
                )
                .optional()
                .map(Option::flatten)
            })
            .await;
        read.unwrap_or_else(|e| {
            self.inner
                .log
                .error(&format!("Couldn't read a machine's session list: {e}"));
            None
        })
    }

    /// The sessions in [`Machines::session_cache`].
    pub(crate) async fn known_sessions(&self, id: &MachineId) -> Vec<KnownSession> {
        let list = self.session_cache(id).await;
        list.and_then(|list| serde_json::from_str::<Known>(&list).ok())
            .map(|known| known.sessions)
            .unwrap_or_default()
    }

    /// Reads the machine's `GET /api/sessions`, stores the answer as it is, and forgets the
    /// launches of the sessions that are not this Hub's any more by it. A machine that is
    /// not up, or an answer that is not `200`, leaves both as they were.
    pub(crate) async fn read_session_list(&self, id: &MachineId) {
        let Route::Up { base, host, token } = self.route(id) else {
            return;
        };
        let request = Request::get(format!("{base}/api/sessions"))
            .header(header::HOST, host)
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .body(Body::empty());
        let Ok(request) = request else {
            return;
        };
        let before = self.launches().of_machine(id).await;
        let read = async {
            let resp = self.http().request(request).await.ok()?;
            if resp.status() != StatusCode::OK {
                return None;
            }
            let body = resp.into_body().collect().await.ok()?.to_bytes();
            String::from_utf8(body.to_vec()).ok()
        };
        let Ok(Some(list)) = tokio::time::timeout(READ_TIMEOUT, read).await else {
            return;
        };
        if let Ok(Owners { sessions }) = serde_json::from_str(&list) {
            let owners: HashMap<_, _> = sessions.into_iter().map(|s| (s.id, s.owner)).collect();
            self.launches().settle(id, before, &owners).await;
        }
        let row_id = id.clone();
        let stored = self
            .inner
            .db
            .call(move |conn| {
                conn.execute(
                    "UPDATE machines SET sessions_cache = ?1 WHERE id = ?2",
                    rusqlite::params![list, row_id],
                )
            })
            .await;
        if let Err(e) = stored {
            self.inner
                .log
                .error(&format!("Couldn't keep a machine's session list: {e}"));
        }
    }
}
