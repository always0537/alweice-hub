use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode, header};
use http_body_util::BodyExt;
use rusqlite::OptionalExtension;
use serde::Deserialize;
use serde_json::Value;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

use super::socket::for_a_browser;
use super::{MachineId, Machines, Route};
use crate::hub::TERMINALS;
use crate::launches::Kind;

#[cfg(test)]
mod tests;

pub const EVERY: Duration = Duration::from_secs(2);

const READ_TIMEOUT: Duration = Duration::from_secs(10);

pub(crate) fn changes_the_list(kind: &str, data: &Value) -> bool {
    match kind {
        "session.added" | "session.removed" | "session.updated" | "session.state" => true,
        "terminal.added" | "terminal.updated" | "terminal.removed" => true,
        "session.patch" => data.get("lead").is_some() || data.get("team").is_some(),
        _ => false,
    }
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
    #[serde(alias = "sessions", alias = "terminals")]
    listed: Vec<Owned>,
}

#[derive(Deserialize)]
struct Owned {
    id: String,
    owner: Option<String>,
}

fn lists_of(features: &[String]) -> &'static [Kind] {
    if features.iter().any(|feature| feature == TERMINALS) {
        &[Kind::Session, Kind::Terminal]
    } else {
        &[Kind::Session]
    }
}

fn path_of(kind: Kind) -> &'static str {
    match kind {
        Kind::Session => "/api/sessions",
        Kind::Terminal => "/api/terminals",
    }
}

fn headers_for(kind: Kind) -> HeaderMap {
    match kind {
        Kind::Session => HeaderMap::new(),
        Kind::Terminal => for_a_browser(None),
    }
}

fn column_of(kind: Kind) -> &'static str {
    match kind {
        Kind::Session => "sessions_cache",
        Kind::Terminal => "terminals_cache",
    }
}

impl Machines {
    pub async fn session_cache(&self, id: &MachineId) -> Option<String> {
        self.cached_list(id, Kind::Session).await
    }

    pub(crate) async fn cached_list(&self, id: &MachineId, kind: Kind) -> Option<String> {
        let row_id = id.clone();
        let column = column_of(kind);
        let read = self
            .inner
            .db
            .call(move |conn| {
                conn.query_row(
                    &format!("SELECT {column} FROM machines WHERE id = ?1"),
                    [row_id],
                    |r| r.get(0),
                )
                .optional()
                .map(Option::flatten)
            })
            .await;
        read.unwrap_or_else(|e| {
            self.inner.log.error(&format!(
                "Couldn't read a machine's {} list: {e}",
                kind.word()
            ));
            None
        })
    }

    pub async fn read_from(&self, id: &MachineId, path: &str) -> Option<String> {
        self.read_with(id, path, HeaderMap::new()).await
    }

    async fn read_with(&self, id: &MachineId, path: &str, extra: HeaderMap) -> Option<String> {
        let Route::Up { base, host, token } = self.route(id) else {
            return None;
        };
        let mut request = Request::get(format!("{base}{path}"))
            .header(header::HOST, host)
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .body(Body::empty())
            .ok()?;
        request.headers_mut().extend(extra);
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

    pub(crate) async fn read_lists(&self, id: &MachineId) {
        let features = self.get(id).map(|m| m.features).unwrap_or_default();
        for kind in lists_of(&features) {
            self.read_list(id, *kind).await;
        }
    }

    async fn read_list(&self, id: &MachineId, kind: Kind) {
        let before = self.launches().of_machine(id, kind).await;
        let read = self.read_with(id, path_of(kind), headers_for(kind));
        let Some(list) = read.await else {
            return;
        };
        if let Ok(Owners { listed }) = serde_json::from_str(&list) {
            let owners: HashMap<_, _> = listed.into_iter().map(|o| (o.id, o.owner)).collect();
            self.launches().settle(id, kind, before, &owners).await;
        }
        let row_id = id.clone();
        let column = column_of(kind);
        let stored = self
            .inner
            .db
            .call(move |conn| {
                conn.execute(
                    &format!("UPDATE machines SET {column} = ?1 WHERE id = ?2"),
                    rusqlite::params![list, row_id],
                )
            })
            .await;
        if let Err(e) = stored {
            self.inner.log.error(&format!(
                "Couldn't keep a machine's {} list: {e}",
                kind.word()
            ));
        }
    }
}
