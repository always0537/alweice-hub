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

pub const EVERY: Duration = Duration::from_secs(2);

const READ_TIMEOUT: Duration = Duration::from_secs(10);

pub(crate) fn changes_the_list(kind: &str) -> bool {
    matches!(
        kind,
        "session.added" | "session.removed" | "session.updated" | "session.state"
    )
}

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

#[derive(Deserialize)]
struct Owners {
    sessions: Vec<Owned>,
}

#[derive(Deserialize)]
struct Owned {
    id: String,
    owner: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct KnownSession {
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) agent_name: String,
    pub(crate) cwd: String,
    pub(crate) updated_at: i64,
    pub(crate) owner: Option<String>,
}

#[derive(Deserialize)]
struct Known {
    sessions: Vec<KnownSession>,
}

impl Machines {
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

    pub(crate) async fn known_sessions(&self, id: &MachineId) -> Vec<KnownSession> {
        let list = self.session_cache(id).await;
        list.and_then(|list| serde_json::from_str::<Known>(&list).ok())
            .map(|known| known.sessions)
            .unwrap_or_default()
    }

    pub async fn session_list(&self, id: &MachineId) -> Option<String> {
        let Route::Up { base, host, token } = self.route(id) else {
            return None;
        };
        let request = Request::get(format!("{base}/api/sessions"))
            .header(header::HOST, host)
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .body(Body::empty())
            .ok()?;
        let read = async {
            let resp = self.http().request(request).await.ok()?;
            if resp.status() != StatusCode::OK {
                return None;
            }
            let body = resp.into_body().collect().await.ok()?.to_bytes();
            String::from_utf8(body.to_vec()).ok()
        };
        tokio::time::timeout(READ_TIMEOUT, read).await.ok()?
    }

    pub(crate) async fn read_session_list(&self, id: &MachineId) {
        let before = self.launches().of_machine(id).await;
        let Some(list) = self.session_list(id).await else {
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
