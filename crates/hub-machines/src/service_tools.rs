use std::collections::VecDeque;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{post, put};
use hub_base::body::{object, whole};
use hub_base::error::ApiError;
use hub_base::log::Log;
use hub_base::store::BUSY_TIMEOUT;
use hub_base::{Db, auth};
use hub_live::caller::Caller;
use hub_live::tool::{Approved, Called, Decision, GivenAccount, Place};
use rusqlite::{Connection, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::watch;

use crate::MachinesState;
use crate::launches::Kind;
use crate::machines::forward::ask_machine;
use crate::machines::{MachineId, MachineView, Machines, Route};

pub(crate) const LISTS_PATH: &str = "/api/service-tools";
pub(crate) const CHANGES_PATH: &str = "/api/service-changes";

const KEPT: usize = 32;

const WRITE_LIMIT: Duration = Duration::from_secs(1);

const SEND_WAIT: Duration = Duration::from_secs(15);

pub(crate) const FEATURE: &str = "service-accounts";

pub(crate) fn routes() -> Router<MachinesState> {
    Router::new()
        .route(&format!("{LISTS_PATH}/{{sha256}}"), put(give))
        .route(CHANGES_PATH, post(change))
}

#[derive(Serialize, Deserialize)]
struct List {
    services: Vec<GivenAccount>,
}

fn write_lists(
    conn: &mut Connection,
    lists: &[(String, String)],
    deadline: Instant,
) -> rusqlite::Result<()> {
    conn.busy_timeout(deadline.saturating_duration_since(Instant::now()))?;
    let written = replace_lists(conn, lists, deadline);
    conn.busy_timeout(BUSY_TIMEOUT)?;
    written
}

fn replace_lists(
    conn: &mut Connection,
    lists: &[(String, String)],
    deadline: Instant,
) -> rusqlite::Result<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if Instant::now() >= deadline {
        let busy = rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY);
        return Err(rusqlite::Error::SqliteFailure(busy, None));
    }
    tx.execute("DELETE FROM service_lists", [])?;
    for (number, body) in lists {
        tx.execute(
            "INSERT INTO service_lists (sha256, body) VALUES (?1, ?2)",
            params![number, body],
        )?;
    }
    tx.commit()
}

fn take_lists(conn: &mut Connection) -> rusqlite::Result<Vec<(String, String)>> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let lists = {
        let mut stmt = tx.prepare("SELECT sha256, body FROM service_lists ORDER BY rowid")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    tx.execute("DELETE FROM service_lists", [])?;
    tx.commit()?;
    Ok(lists)
}

#[async_trait::async_trait]
pub trait ServiceCalls: Send + Sync {
    fn tools(&self, machine: &str) -> Vec<GivenAccount>;
    async fn call(
        &self,
        machine: &str,
        session: &str,
        from: &Place,
        tool: &str,
        args: Value,
        approved: Option<Approved>,
    ) -> Called;
    async fn decide(&self, machine: &str, session: &str, from: &Place, tool: &str) -> Decision;
    fn changed(&self) -> watch::Receiver<u64>;
}

pub struct ServiceTools {
    log: Log,
    calls: OnceLock<Arc<dyn ServiceCalls>>,
    lists: Mutex<VecDeque<(String, Arc<Vec<GivenAccount>>)>>,
    changes: watch::Sender<u64>,
}

fn takes_tools(machine: &MachineView) -> bool {
    machine.features.iter().any(|feature| feature == FEATURE)
}

impl ServiceTools {
    pub(crate) fn new(log: Log) -> ServiceTools {
        ServiceTools {
            log,
            calls: OnceLock::new(),
            lists: Mutex::default(),
            changes: watch::Sender::default(),
        }
    }

    pub(crate) fn set_calls(&self, calls: Arc<dyn ServiceCalls>) {
        let _ = self.calls.set(calls);
    }

    pub(crate) fn calls(&self) -> Option<&Arc<dyn ServiceCalls>> {
        self.calls.get()
    }

    pub(crate) async fn send(
        &self,
        machines: &Machines,
        machine: &MachineId,
    ) -> Option<HeaderValue> {
        let view = machines.get(machine).filter(takes_tools)?;
        let services = self.calls()?.tools(machine);
        if services.is_empty() {
            return None;
        }
        let list = serde_json::to_string(&List { services }).ok()?;
        let number = auth::sha256_hex(&list);
        let path = format!("{LISTS_PATH}/{number}");
        match sent(machines, machine, Method::PUT, &path, list).await {
            Ok(()) => HeaderValue::from_str(&number).ok(),
            Err(why) => {
                self.log.error(&format!(
                    "Machine {} did not take the list of the services' tools; a session that \
                     starts there now has none of them: {why}",
                    view.name
                ));
                None
            }
        }
    }

    pub(crate) async fn tell_changes(
        self: Arc<Self>,
        machines: Machines,
        mut changed: watch::Receiver<u64>,
        mut closing: watch::Receiver<bool>,
    ) {
        loop {
            tokio::select! {
                changed = changed.changed() => if changed.is_err() {
                    return;
                },
                _ = closing.wait_for(|closing| *closing) => return,
            }
            for machine in machines.list().into_iter().filter(takes_tools) {
                let (this, machines) = (self.clone(), machines.clone());
                tokio::spawn(async move { this.tell(&machines, &machine).await });
            }
        }
    }

    async fn tell(&self, machines: &Machines, machine: &MachineView) {
        let is_up = matches!(machines.route(&machine.id), Route::Up { .. });
        if !is_up
            || machines
                .launches()
                .of_machine(&machine.id, Kind::Session)
                .await
                .is_empty()
        {
            return;
        }
        let body = "{}".to_string();
        if let Err(why) = sent(machines, &machine.id, Method::POST, CHANGES_PATH, body).await {
            self.log.error(&format!(
                "Machine {} was not told of a change of the services: {why}",
                machine.name
            ));
        }
    }

    pub fn changed(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }

    pub(crate) fn note_change(&self) {
        self.changes.send_modify(|changes| *changes += 1);
    }

    fn keep(&self, number: String, services: Vec<GivenAccount>) {
        let mut lists = self.lists.lock().unwrap_or_else(PoisonError::into_inner);
        lists.retain(|(known, _)| *known != number);
        if lists.len() == KEPT {
            lists.pop_front();
        }
        lists.push_back((number, Arc::new(services)));
    }

    pub(crate) async fn keep_over_the_stop(&self, db: &Db) {
        let deadline = Instant::now() + WRITE_LIMIT;
        let lists = self.lists_as_text();
        let write = db.call(move |conn| write_lists(conn, &lists, deadline));
        let why = match tokio::time::timeout_at(deadline.into(), write).await {
            Ok(Ok(())) => return,
            Ok(Err(why)) => why,
            Err(_) => "the database was busy".to_string(),
        };
        self.log.error(&format!(
            "The sessions of other Hubs will come back without the services' tools: {why}"
        ));
    }

    fn lists_as_text(&self) -> Vec<(String, String)> {
        let lists = self.lists.lock().unwrap_or_else(PoisonError::into_inner);
        lists
            .iter()
            .filter_map(|(number, services)| {
                let services = services.to_vec();
                let body = serde_json::to_string(&List { services }).ok()?;
                Some((number.clone(), body))
            })
            .collect()
    }

    pub(crate) async fn take_back(&self, db: &Db) {
        let lists = match db.call(take_lists).await {
            Ok(lists) => lists,
            Err(e) => {
                self.log.error(&format!(
                    "Couldn't read the lists of the services' tools from before the stop: {e}"
                ));
                return;
            }
        };
        for (number, body) in lists {
            if let Ok(list) = serde_json::from_str::<List>(&body) {
                self.keep(number, list.services);
            }
        }
    }

    pub fn given(&self, session: &str, from: Option<&str>) -> Arc<Vec<GivenAccount>> {
        let Some(number) = from else {
            return Arc::default();
        };
        self.list(number).unwrap_or_else(|| {
            self.log.error(&format!(
                "Session {session} starts without the tools of the services: the list {number} \
                 the Hub that starts it gave is not known"
            ));
            Arc::default()
        })
    }

    fn list(&self, number: &str) -> Option<Arc<Vec<GivenAccount>>> {
        let mut lists = self.lists.lock().unwrap_or_else(PoisonError::into_inner);
        let at = lists.iter().position(|(known, _)| known == number)?;
        let used = lists.remove(at)?;
        let services = used.1.clone();
        lists.push_back(used);
        Some(services)
    }
}

async fn sent(
    machines: &Machines,
    machine: &MachineId,
    method: Method,
    path: &str,
    body: String,
) -> Result<(), String> {
    let none = HeaderMap::new();
    let sending = ask_machine(machines, machine, method, path, none, Some(body.into()));
    match tokio::time::timeout(SEND_WAIT, sending).await {
        Ok(Ok((StatusCode::NO_CONTENT, _))) => Ok(()),
        Ok(Ok((status, _))) => Err(format!("it answered {status}")),
        Ok(Err(e)) => Err(format!("{e:?}")),
        Err(_) => Err("it did not answer in time".to_string()),
    }
}

async fn give(
    State(state): State<MachinesState>,
    caller: Caller,
    Path(number): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if matches!(caller, Caller::Here) {
        return ApiError::token_required().into_response();
    }
    let services = whole(body).and_then(|body| {
        let bad = || ApiError::bad_request("The body must be the list its path names.");
        let text = str::from_utf8(&body).map_err(|_| bad())?;
        if auth::sha256_hex(text) != number {
            return Err(bad());
        }
        let list: List = serde_json::from_str(text).map_err(|_| bad())?;
        Ok(list.services)
    });
    match services {
        Ok(services) => {
            state.services.keep(number, services);
            StatusCode::NO_CONTENT.into_response()
        }
        Err(e) => e.into_response(),
    }
}

async fn change(
    State(state): State<MachinesState>,
    caller: Caller,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if matches!(caller, Caller::Here) {
        return ApiError::token_required().into_response();
    }
    if let Err(e) = object(body) {
        return e.into_response();
    }
    state.services.note_change();
    StatusCode::NO_CONTENT.into_response()
}

#[cfg(test)]
pub(crate) mod tests;
