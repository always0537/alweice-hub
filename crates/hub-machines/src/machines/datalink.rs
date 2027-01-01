use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::body::{Body, Bytes};
use axum::http::header::{self, HeaderMap, HeaderValue};
use axum::http::{Method, Request};
use axum::response::Response;
use hub_base::auth::{VIA_BROWSER, VIA_HEADER};
use hub_base::guard::UPLOAD_HEADER;
use serde_json::Value;

use super::forward::{NotSent, Outgoing, Target, request_headers, send_once, send_to};
use super::remote::RemoteKind;
use super::{MachineId, MachineState, Machines, Route, close_both, pinned_of, watch_data};

#[cfg(test)]
mod tests;

pub type Older = MachineId;

pub const LOCAL: &str = "local";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkError {
    MachineOffline,
    Updating,
    Incompatible { need: String, older: Older },
    Tunnel(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransferError {
    Unreachable(String),
    Offline,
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

#[derive(Clone)]
pub struct DataLinks {
    machines: Machines,
    local_version: String,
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

    pub async fn client(&self, m: &MachineId) -> Result<TransferClient, LinkError> {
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

    pub fn incompatible(&self, m: &MachineId) -> (String, Older) {
        let view = self.machines.get(m);
        let remote_api = view.as_ref().and_then(|v| v.remote_api);
        if remote_api.is_some_and(|api| api < hub_base::API_VERSION) {
            (self.local_version.clone(), m.clone())
        } else {
            (
                view.and_then(|v| v.remote_version).unwrap_or_default(),
                LOCAL.to_string(),
            )
        }
    }

    async fn data_base(&self, m: &MachineId) -> Result<String, LinkError> {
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
    pub(super) fn data_port(&self, id: &MachineId) -> Option<u16> {
        let table = self.inner.table();
        let entry = table.entries.get(id)?;
        if entry.state != MachineState::Connected {
            return None;
        }
        entry.link.as_ref()?.data.as_ref().map(|d| d.local_port)
    }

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

pub struct TransferClient {
    id: MachineId,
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
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn local_port(&self) -> u16 {
        self.base
            .rsplit(':')
            .next()
            .and_then(|p| p.parse().ok())
            .unwrap_or(0)
    }

    pub async fn send(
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

    pub async fn send_stream(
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

#[cfg(feature = "testing")]
impl TransferClient {
    pub fn for_test(base: &str) -> TransferClient {
        use std::collections::HashMap;

        use super::{Entry, Link, MachineRow, RunsHere, Setup, SshRemote, http_client};
        use crate::self_update::UpdateResult;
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
                db: hub_base::Db::new(conn),
                log: hub_base::log::Log::new(&dir),
                clock: Arc::new(hub_base::clock::SystemClock),
                followed: Vec::new(),
                update_ended: Arc::new(|_: &MachineRow, _: &UpdateResult| {}),
                publish: Arc::new(|_: &str, _: Value| {}),
                start_wait: std::time::Duration::from_secs(1),
                data_links: false,
                releases: None,
                connect_scripts: HashMap::new(),
                script_runner: Arc::new(RunsHere::default()),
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
