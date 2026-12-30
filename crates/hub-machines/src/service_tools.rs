//! The tools of the outside services (PRD-72) for a session that runs on one machine and is another
//! Hub's. The Hub that owns the session is signed in and decides about each call; the machine the
//! agent runs on only gets the list of tools ([`ServiceTools::send`], [`give`]), before the session
//! starts, and passes the calls on (`messages::services`). When something changes at the owner, it
//! says so to the machines with sessions of its own ([`ServiceTools::tell_changes`]), and no more
//! than that: they ask again what became of their open questions.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use axum::Router;
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{post, put};
use hub_base::auth::sha256_hex;
use hub_base::body::{object, whole};
use hub_base::caller::Caller;
use hub_base::error::ApiError;
use hub_base::log::Log;
use hub_base::tool::{Approved, Called, Decision, GivenService, Place};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::watch;

use crate::MachinesState;
use crate::errors;
use crate::machines::forward::ask_machine;
use crate::machines::{MachineId, MachineView, Machines, Route};

pub(crate) const LISTS_PATH: &str = "/api/service-tools";
pub(crate) const CHANGES_PATH: &str = "/api/service-changes";

/// How many lists are kept: a Hub sends its list again before each start.
const KEPT: usize = 32;

/// How long a machine may take to take a list or a change; a session then starts without the list.
const SEND_WAIT: Duration = Duration::from_secs(15);

/// What a Hub's `features` have when it takes the lists.
pub(crate) const FEATURE: &str = "service-tools";

pub(crate) fn routes() -> Router<MachinesState> {
    Router::new()
        .route(&format!("{LISTS_PATH}/{{sha256}}"), put(give))
        .route(CHANGES_PATH, post(change))
}

/// The body of `PUT /api/service-tools/{sha256}`.
#[derive(Serialize, Deserialize)]
struct List {
    services: Vec<GivenService>,
}

/// The services this Hub is signed in to, for its own sessions on the other machines. `machine` is
/// the id of the one a session runs on.
#[async_trait::async_trait]
pub trait ServiceCalls: Send + Sync {
    /// The tools of each service, with the switches of `machine`.
    fn tools(&self, machine: &str) -> Vec<GivenService>;
    /// As [`ToolSource::call`](hub_base::tool::ToolSource::call), for an agent at `from`.
    async fn call(
        &self,
        machine: &str,
        session: &str,
        from: &Place,
        tool: &str,
        args: Value,
        approved: Option<Approved>,
    ) -> Called;
    /// As [`ToolSource::decide`](hub_base::tool::ToolSource::decide).
    async fn decide(&self, machine: &str, session: &str, from: &Place, tool: &str) -> Decision;
    /// As [`ToolSource::changed`](hub_base::tool::ToolSource::changed).
    fn changed(&self) -> watch::Receiver<u64>;
}

/// What this Hub and the others give each other's sessions of the services.
pub struct ServiceTools {
    log: Log,
    /// Set once, before any machine connects: the services are made after the machines.
    calls: OnceLock<Arc<dyn ServiceCalls>>,
    /// The lists other Hubs gave, by their SHA-256; the one used last comes last.
    lists: Mutex<VecDeque<(String, Arc<Vec<GivenService>>)>>,
    /// See [`ServiceTools::changed`].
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

    /// Sends `machine` the tools for a session this Hub starts there next, each time: the machine may
    /// have forgotten them. The value of the header that then names them; `None` when the session
    /// starts without.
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
        // Texts, booleans and JSON always serialize.
        let list = serde_json::to_string(&List { services }).ok()?;
        let number = sha256_hex(&list);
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

    /// Tells the machines with sessions of this Hub's own of each change of `changed`, until the
    /// core stops (`closing`). Neither waited for nor said again: a machine out of reach looks
    /// again by itself once this Hub's relay is back.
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
        if !is_up || machines.launches().of_machine(&machine.id).await.is_empty() {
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

    /// Goes up by one when something may have changed at a Hub that owns a session here.
    pub fn changed(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }

    pub(crate) fn note_change(&self) {
        self.changes.send_modify(|changes| *changes += 1);
    }

    fn keep(&self, number: String, services: Vec<GivenService>) {
        let mut lists = self.lists.lock().unwrap_or_else(PoisonError::into_inner);
        lists.retain(|(known, _)| *known != number);
        if lists.len() == KEPT {
            lists.pop_front();
        }
        lists.push_back((number, Arc::new(services)));
    }

    /// The list a Hub gave with this number, unless too many others came since.
    pub fn list(&self, number: &str) -> Option<Arc<Vec<GivenService>>> {
        let mut lists = self.lists.lock().unwrap_or_else(PoisonError::into_inner);
        let at = lists.iter().position(|(known, _)| known == number)?;
        let used = lists.remove(at)?;
        let services = used.1.clone();
        lists.push_back(used);
        Some(services)
    }
}

/// Sends `body` to `machine`; why it did not take it.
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

/// `PUT /api/service-tools/{sha256}` with `{"services":[{"tools":[…],"switches":{…}}]}`: the tools
/// another Hub gives the session it starts next, which names them by the SHA-256 of this body
/// (`X-Alweice-Services`). Only with the token.
async fn give(
    State(state): State<MachinesState>,
    caller: Caller,
    Path(number): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if matches!(caller, Caller::Here) {
        return errors::token_required().into_response();
    }
    let services = whole(body).and_then(|body| {
        let bad = || ApiError::bad_request("The body must be the list its path names.");
        let text = str::from_utf8(&body).map_err(|_| bad())?;
        if sha256_hex(text) != number {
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

/// `POST /api/service-changes` with `{}`: something changed at another Hub that owns sessions here.
/// Only with the token; no launch is asked for, as all that comes of it is that the owners of the
/// open questions are asked again.
async fn change(
    State(state): State<MachinesState>,
    caller: Caller,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if matches!(caller, Caller::Here) {
        return errors::token_required().into_response();
    }
    if let Err(e) = object(body) {
        return e.into_response();
    }
    state.services.note_change();
    StatusCode::NO_CONTENT.into_response()
}

#[cfg(test)]
mod tests;
