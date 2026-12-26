//! The file transfers' way to a remote machine (PRD-39, DESIGN-39 I9): a [`TransferClient`] over
//! the machine's data link, the second forward that opens and closes with its connection
//! (ADR-39-1). [`DataLinks::client`] says first why a machine cannot be used, in the order the
//! waiting transfers need: updating, offline, incompatible; only then is the data link opened
//! again when it ended by itself. It never connects a machine again (PRD-33 decision 16).
//!
//! Every request carries the machine's token and `X-Alweice-Via: browser` (a transfer is the
//! user's, asked for in the browser) and nothing of this core's: no cookie, token or `Origin`.
//! It has no overall time limit: a transfer fails only once its connection breaks.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::body::{Body, Bytes};
use axum::http::header::{self, HeaderMap, HeaderValue};
use axum::http::{Method, Request};
use axum::response::Response;
use serde_json::Value;

use super::forward::{NotSent, Outgoing, Target, request_headers, send_once, send_to};
use super::remote::RemoteKind;
use super::{MachineId, MachineState, Machines, Route, close_both, pinned_of, watch_data};
use crate::auth::{VIA_BROWSER, VIA_HEADER};
use crate::guard::UPLOAD_HEADER;

#[cfg(test)]
mod tests;

/// The machine whose Hub is the older one: a machine's id, or [`LOCAL`] for this one.
pub(crate) type Older = MachineId;

/// [`Older`] naming this machine.
pub(crate) const LOCAL: &str = "local";

/// Why a machine gives no [`TransferClient`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LinkError {
    /// Not connected, or not on the list.
    MachineOffline,
    /// Its Hub updates.
    Updating,
    /// Connected, but its API is not this core's: `need` is the version the older Hub needs
    /// (the newer one's), `older` which Hub that is.
    Incompatible { need: String, older: Older },
    /// The data link could not be opened: why.
    Tunnel(String),
}

/// Why a [`TransferClient`] request has no answer to give back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TransferError {
    /// No answer: the connection could not be made or broke off (network, the remote core gone).
    Unreachable(String),
    /// The remote's sign-in turned it away and its token could not be read again: the machine
    /// was taken offline (`hub_missing`). Also when the machine was found offline before the
    /// request went out, or after its token was read again.
    Offline,
    /// A streamed request was turned away at the remote's sign-in, and a new token was read:
    /// send it again from the start.
    Retry,
}

impl From<NotSent> for TransferError {
    fn from(e: NotSent) -> TransferError {
        match e {
            NotSent::NotConnected(why) | NotSent::Unreachable(why) => {
                TransferError::Unreachable(why)
            }
            NotSent::Invalid => TransferError::Unreachable("not a valid request".to_string()),
            NotSent::Gone(Route::Incompatible) => {
                TransferError::Unreachable("the machine is no longer compatible".to_string())
            }
            NotSent::Gone(_) | NotSent::HubMissing => TransferError::Offline,
            NotSent::TokenRenewed => TransferError::Retry,
        }
    }
}

/// The data links of every machine. Cheap to clone; the clones share everything.
#[derive(Clone)]
pub(crate) struct DataLinks {
    machines: Machines,
    /// This core's version, the one an older remote needs.
    local_version: String,
    /// One per machine, held while its data link opens: two transfers asking at once open one.
    opening: Arc<Mutex<HashMap<MachineId, Arc<tokio::sync::Mutex<()>>>>>,
}

impl DataLinks {
    pub(crate) fn new(machines: Machines, local_version: String) -> DataLinks {
        DataLinks {
            machines,
            local_version,
            opening: Arc::default(),
        }
    }

    /// A client for machine `m`'s data link, opened again when it is not open.
    pub(crate) async fn client(&self, m: &MachineId) -> Result<TransferClient, LinkError> {
        if self.machines.is_updating(m) {
            return Err(LinkError::Updating);
        }
        match self.machines.route(m) {
            Route::Up { .. } => {}
            Route::Offline => return Err(LinkError::MachineOffline),
            Route::Incompatible => {
                let (need, older) = self.incompatible(m);
                return Err(LinkError::Incompatible { need, older });
            }
        }
        let base = self.data_base(m).await?;
        Ok(TransferClient {
            id: m.clone(),
            base,
            machines: self.machines.clone(),
        })
    }

    /// For an incompatible machine `m`: the version the older Hub needs, and which Hub that is
    /// (DESIGN-39 detail 22).
    pub(crate) fn incompatible(&self, m: &MachineId) -> (String, Older) {
        let view = self.machines.get(m);
        let remote_api = view.as_ref().and_then(|v| v.remote_api);
        if remote_api.is_some_and(|api| api < crate::API_VERSION) {
            (self.local_version.clone(), m.clone())
        } else {
            (
                view.and_then(|v| v.remote_version).unwrap_or_default(),
                LOCAL.to_string(),
            )
        }
    }

    async fn data_base(&self, m: &MachineId) -> Result<String, LinkError> {
        // A machine of `connect_for_test` has no SSH: its route leads straight to the remote.
        #[cfg(feature = "test-hooks")]
        if self.machines.is_for_test(m)
            && let Route::Up { base, .. } = self.machines.route(m)
        {
            return Ok(base);
        }
        if let Some(port) = self.machines.data_port(m) {
            return Ok(local_base(port));
        }
        let opening = self.opening_lock(m);
        let _held = opening.lock().await;
        // Another transfer may have opened it while this one waited.
        if let Some(port) = self.machines.data_port(m) {
            return Ok(local_base(port));
        }
        self.machines.open_data_link(m).await.map(local_base)
    }

    fn opening_lock(&self, m: &MachineId) -> Arc<tokio::sync::Mutex<()>> {
        let mut all = self.opening.lock().unwrap_or_else(|p| p.into_inner());
        all.entry(m.clone()).or_default().clone()
    }
}

fn local_base(port: u16) -> String {
    format!("http://127.0.0.1:{port}")
}

impl Machines {
    /// The local port of machine `id`'s data link, while it is open.
    pub(super) fn data_port(&self, id: &MachineId) -> Option<u16> {
        let table = self.inner.table();
        let entry = table.entries.get(id)?;
        if entry.state != MachineState::Connected {
            return None;
        }
        entry.link.as_ref()?.data.as_ref().map(|d| d.local_port)
    }

    /// Opens a data link for the connection machine `id` has now, to the remote core's port of
    /// that connection; its local port.
    async fn open_data_link(&self, id: &MachineId) -> Result<u16, LinkError> {
        let found = {
            let table = self.inner.table();
            table.entries.get(id).and_then(|e| match &e.link {
                Some(link) if e.state == MachineState::Connected => {
                    Some((e.generation, e.row.clone(), link.remote_port))
                }
                _ => None,
            })
        };
        let Some((generation, row, remote_port)) = found else {
            return Err(LinkError::MachineOffline);
        };
        let p = pinned_of(&row).map_err(|e| LinkError::Tunnel(e.to_string()))?;
        let forward = self
            .inner
            .remote
            .forward(&p, remote_port, &RemoteKind::of(&row.os).data_hold())
            .await
            .map_err(|e| LinkError::Tunnel(e.to_string()))?;
        let local_port = forward.local_port();
        let refused = {
            let mut table = self.inner.table();
            let serial = table.next_data_serial();
            match table.entries.get_mut(id) {
                Some(entry)
                    if entry.generation == generation && entry.state == MachineState::Connected =>
                {
                    match entry.link.as_mut() {
                        Some(link) if link.data.is_none() => {
                            link.data =
                                Some(watch_data(&self.inner, id, generation, serial, forward));
                            None
                        }
                        _ => Some(forward),
                    }
                }
                _ => Some(forward),
            }
        };
        match refused {
            None => Ok(local_port),
            Some(forward) => {
                close_both(forward, None).await;
                Err(LinkError::Tunnel("the machine reconnected".to_string()))
            }
        }
    }
}

/// Requests to one machine's hub over its data link, for the file transfers. The `Host` and
/// token are the machine's route's when each request goes out.
pub(crate) struct TransferClient {
    id: MachineId,
    /// The data link's local end, `http://127.0.0.1:<port>`.
    base: String,
    machines: Machines,
}

impl std::fmt::Debug for TransferClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TransferClient")
            .field("id", &self.id)
            .field("base", &self.base)
            .finish_non_exhaustive()
    }
}

impl TransferClient {
    /// Lets the tests tell the data link from the connection's first forward.
    #[cfg(any(test, feature = "test-hooks"))]
    pub(crate) fn local_port(&self) -> u16 {
        self.base
            .rsplit(':')
            .next()
            .and_then(|p| p.parse().ok())
            .unwrap_or(0)
    }

    /// `method` `path` (with its query) with a body that can be sent again (`None`, or JSON):
    /// once more with a new token when the remote's sign-in turns it away.
    pub(crate) async fn send(
        &self,
        method: Method,
        path: &str,
        json: Option<&Value>,
    ) -> Result<Response<Body>, TransferError> {
        let first = self.target()?;
        let mut extra = via_browser();
        let body = match json {
            Some(value) => {
                extra.insert(
                    header::CONTENT_TYPE,
                    HeaderValue::from_static("application/json"),
                );
                Bytes::from(value.to_string())
            }
            None => Bytes::new(),
        };
        let none = HeaderMap::new();
        let out = Outgoing {
            method: &method,
            path,
            headers: &none,
            extra,
            body,
        };
        Ok(send_to(&self.machines, &self.id, first, Some(&self.base), &out).await?)
    }

    /// A streamed body of `len` bytes (`application/octet-stream`, `X-Alweice-Upload: 1`), sent
    /// once.
    pub(crate) async fn send_stream(
        &self,
        method: Method,
        path: &str,
        len: u64,
        body: Body,
    ) -> Result<Response<Body>, TransferError> {
        let to = self.target()?;
        let mut req = Request::builder()
            .method(method)
            .uri(format!("{}{path}", to.base))
            .body(body)
            .map_err(|e| TransferError::Unreachable(e.to_string()))?;
        let headers = req.headers_mut();
        *headers = request_headers(&HeaderMap::new(), &to.host, &to.token);
        headers.extend(via_browser());
        headers.insert(UPLOAD_HEADER, HeaderValue::from_static("1"));
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/octet-stream"),
        );
        // The body is a stream, so the client library cannot know its length.
        headers.insert(header::CONTENT_LENGTH, HeaderValue::from(len));
        Ok(send_once(&self.machines, &self.id, req).await?)
    }

    /// The data link with the route's `Host` and token as they are now: a token read again since
    /// the client was made is the one that goes out.
    fn target(&self) -> Result<Target, TransferError> {
        match self.machines.route(&self.id) {
            Route::Up { host, token, .. } => Ok(Target {
                base: self.base.clone(),
                host,
                token,
            }),
            Route::Offline => Err(TransferError::Offline),
            Route::Incompatible => Err(TransferError::Unreachable(
                "the machine is no longer compatible".to_string(),
            )),
        }
    }
}

#[cfg(test)]
impl TransferClient {
    /// A client of a machine `m1` that is up, whose requests go to `base`
    /// (`http://127.0.0.1:<port>`) with the token `t`. Needs a tokio runtime.
    pub(crate) fn for_test(base: &str) -> TransferClient {
        use super::{Entry, Link, MachineRow, Setup, SshRemote, http_client};
        let dir = std::env::temp_dir();
        let ssh = hub_ssh::Ssh::new(dir.clone(), dir.join("askpass"));
        let http = http_client();
        let conn = rusqlite::Connection::open_in_memory().expect("an in-memory database");
        let machines = Machines::new(
            Vec::new(),
            Setup {
                remote: Arc::new(SshRemote {
                    ssh: ssh.clone(),
                    http: http.clone(),
                }),
                ssh,
                http,
                db: crate::server::Db::new(conn),
                log: crate::log::Log::new(&dir),
                publish: Arc::new(|_: &str, _: Value| {}),
                start_wait: std::time::Duration::from_secs(1),
                data_links: false,
                releases: None,
            },
        );
        let id: MachineId = "m1".to_string();
        let mut entry = Entry::new(MachineRow {
            id: id.clone(),
            name: "box-m1".into(),
            target: "wc@box.example".into(),
            host_key_alias: "alweice-m1".into(),
            remote_hub_id: None,
            dedupe_key: "hub-m1".into(),
            os: "linux".into(),
            created_at: 0,
            trusted_build: None,
        });
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let host = base.trim_start_matches("http://").to_string();
        let port = host
            .rsplit(':')
            .next()
            .and_then(|p| p.parse().ok())
            .unwrap_or(0);
        entry.state = MachineState::Connected;
        entry.link = Some(Link {
            base: base.to_string(),
            host,
            token: "t".to_string(),
            local_port: port,
            remote_port: port,
            stop,
            watcher: tokio::spawn(async move {
                let _ = stopped.await;
            }),
            data: None,
        });
        machines.inner.table().entries.insert(id.clone(), entry);
        TransferClient {
            id,
            base: base.to_string(),
            machines,
        }
    }
}

fn via_browser() -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(VIA_HEADER, HeaderValue::from_static(VIA_BROWSER));
    headers
}
