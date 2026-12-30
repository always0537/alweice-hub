//! Machines the tests connect without SSH: the route is the test's (another core in the same
//! process, or a fake remote), and so is the token `refresh_token` reads.

use axum::body::Body;
use axum::http::Method;
use axum::response::Response;
use rusqlite::params;
use tokio::sync::oneshot;

use super::datalink::{DataLinks, TransferClient};
use super::update::Reread;
use super::{
    Entry, HUB_TIMEOUT, Link, MachineId, MachineRow, MachineState, Machines, OpenError, Route,
    parse_hub, start_failed,
};

impl Machines {
    /// Puts `row` on the list (and in `machines`, unless a row with its id is there) and makes it
    /// connected with `route`: `Up` is compatible, `Incompatible` is not. `Offline` only lists
    /// it. Says so with `machine.state`, as a real connection does. Its forward is nothing: the
    /// route stays as given until `disconnect` or `remove`.
    pub async fn connect_for_test(&self, row: MachineRow, route: Route) {
        let r = row.clone();
        let stored = self
            .inner
            .db
            .call(move |conn| {
                conn.execute(
                    "INSERT OR IGNORE INTO machines (id, name, target, host_key_alias,
                                                     remote_hub_id, dedupe_key, os, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![
                        r.id,
                        r.name,
                        r.target,
                        r.host_key_alias,
                        r.remote_hub_id,
                        r.dedupe_key,
                        r.os,
                        r.created_at
                    ],
                )
            })
            .await;
        stored.expect("the test machine's row");
        let (base, host, token, compatible) = match route {
            Route::Up { base, host, token } => (base, host, token, true),
            Route::Incompatible => (String::new(), String::new(), String::new(), false),
            Route::Offline => {
                self.insert(row);
                return;
            }
        };
        let id = row.id.clone();
        let old = {
            let mut table = self.inner.table();
            let generation = table.next_generation();
            let entry = table
                .entries
                .entry(id.clone())
                .or_insert_with(|| Entry::new(row.clone()));
            entry.row = row;
            let (stop, stopped) = oneshot::channel::<()>();
            let port_of = |s: &str| s.rsplit(':').next().and_then(|p| p.parse().ok());
            let old = entry.link.replace(Link {
                local_port: port_of(&base).unwrap_or(0),
                remote_port: port_of(&host).unwrap_or(0),
                base,
                host,
                token,
                stop,
                watcher: tokio::spawn(async move {
                    let _ = stopped.await;
                }),
                // No SSH, so no data link: a transfer goes to `base` (`DataLinks::client`).
                data: None,
            });
            entry.generation = generation;
            entry.state = MachineState::Connected;
            entry.reason = None;
            entry.warnings.clear();
            entry.compatible = compatible;
            let api = if compatible {
                hub_base::API_VERSION
            } else {
                hub_base::API_VERSION + 1
            };
            entry.remote_api = Some(api);
            entry.remote_version = Some("0.0.0-test".to_string());
            // The test remotes are this version of the core.
            entry.features = crate::hub::FEATURES.iter().map(|f| f.to_string()).collect();
            entry.forget_running_update();
            entry.for_test = true;
            self.inner.emit(entry);
            old
        };
        if let Some(old) = old {
            old.end().await;
        }
        self.pick_up_lost_update(&id);
    }

    /// The token the next `refresh_token` of a machine of `connect_for_test` reads; without
    /// one it reads nothing (`false`).
    pub fn set_token_for_test(&self, id: &MachineId, token: &str) {
        self.inner
            .table()
            .next_tokens
            .insert(id.clone(), token.to_string());
    }

    /// What the core of a machine of `connect_for_test` can do, as if it were an older one.
    pub fn set_features_for_test(&self, id: &MachineId, features: &[&str]) {
        if let Some(entry) = self.inner.table().entries.get_mut(id) {
            entry.features = features.iter().map(|f| f.to_string()).collect();
        }
    }

    /// The steps through the forward again (after an update or a restart), for a machine of
    /// `connect_for_test`: it has no SSH, so only `GET /api/hub` is read again; the token,
    /// warnings and hub id stay.
    pub(super) async fn reread_for_test(
        &self,
        local_port: u16,
        host: &str,
        token: &str,
        wanted: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<Reread, OpenError> {
        let hub = self
            .inner
            .remote
            .get(
                local_port,
                host,
                crate::hub::HUB_PATH,
                Some(token),
                HUB_TIMEOUT,
            )
            .await;
        if !wanted() {
            return Err(OpenError::Abandoned);
        }
        let (api, version, features) = match hub {
            Ok((200, body)) => parse_hub(&body),
            _ => None,
        }
        .ok_or_else(|| start_failed("GET /api/hub gave no api"))?;
        Ok(Reread {
            token: None,
            warnings: None,
            api,
            version,
            features,
            hub_id: None,
        })
    }

    pub(super) fn is_for_test(&self, id: &MachineId) -> bool {
        self.inner
            .table()
            .entries
            .get(id)
            .is_some_and(|e| e.for_test)
    }

    /// `refresh_token` of a machine of `connect_for_test`; `None` for any other machine.
    pub(super) fn token_for_test(&self, id: &MachineId) -> Option<bool> {
        let mut table = self.inner.table();
        if !table.entries.get(id).is_some_and(|e| e.for_test) {
            return None;
        }
        let Some(token) = table.next_tokens.remove(id) else {
            return Some(false);
        };
        match table.entries.get_mut(id).and_then(|e| e.link.as_mut()) {
            Some(link) => {
                link.token = token;
                Some(true)
            }
            None => Some(false),
        }
    }
}

impl DataLinks {
    /// `method` `path` to machine `id` with the file transfers' client ([`DataLinks::client`],
    /// [`TransferClient::send`]): the status, the body and the local port the request went to.
    /// `Err` is the `Debug` text of the `LinkError` or `TransferError`.
    pub async fn request_for_test(
        &self,
        id: &str,
        method: &str,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> Result<(u16, Vec<u8>, u16), String> {
        let (client, method) = self.client_for_test(id, method).await?;
        let resp = client
            .send(method, path, body.as_ref())
            .await
            .map_err(|e| format!("{e:?}"))?;
        read(resp, client.local_port()).await
    }

    /// [`DataLinks::request_for_test`] with `body` streamed ([`TransferClient::send_stream`]).
    pub async fn stream_for_test(
        &self,
        id: &str,
        method: &str,
        path: &str,
        body: Vec<u8>,
    ) -> Result<(u16, Vec<u8>, u16), String> {
        let (client, method) = self.client_for_test(id, method).await?;
        let len = body.len() as u64;
        let resp = client
            .send_stream(method, path, len, Body::from(body))
            .await
            .map_err(|e| format!("{e:?}"))?;
        read(resp, client.local_port()).await
    }

    async fn client_for_test(
        &self,
        id: &str,
        method: &str,
    ) -> Result<(TransferClient, Method), String> {
        let client = self.client(&id.to_string()).await;
        let client = client.map_err(|e| format!("{e:?}"))?;
        let method = Method::from_bytes(method.as_bytes()).map_err(|e| e.to_string())?;
        Ok((client, method))
    }
}

async fn read(resp: Response, port: u16) -> Result<(u16, Vec<u8>, u16), String> {
    let status = resp.status().as_u16();
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .map_err(|e| e.to_string())?;
    Ok((status, body.to_vec(), port))
}
