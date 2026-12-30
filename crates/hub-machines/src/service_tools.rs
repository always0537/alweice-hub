//! The tools of the outside services (PRD-72) for a session that runs on one machine and is another
//! Hub's. The Hub that owns the session is signed in and decides about each call; the machine the
//! agent runs on only gets the list of tools ([`give`]), before the session starts, and passes the
//! calls on (`messages::services`).

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use axum::Router;
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::put;
use hub_base::auth::sha256_hex;
use hub_base::body::whole;
use hub_base::caller::Caller;
use hub_base::error::ApiError;
use hub_base::tool::{Approved, Called, Decision, GivenService, Place};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::watch;

use crate::MachinesState;
use crate::errors;

pub(crate) const LISTS_PATH: &str = "/api/service-tools";

/// How many lists are kept: a Hub sends its list again before each start.
const KEPT: usize = 32;

pub(crate) fn routes() -> Router<MachinesState> {
    Router::new().route(&format!("{LISTS_PATH}/{{sha256}}"), put(give))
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
#[derive(Default)]
pub struct ServiceTools {
    /// Set once, before any machine connects: the services are made after the machines.
    calls: OnceLock<Arc<dyn ServiceCalls>>,
    /// The lists other Hubs gave, by their SHA-256; the one used last comes last.
    lists: Mutex<VecDeque<(String, Arc<Vec<GivenService>>)>>,
}

impl ServiceTools {
    pub(crate) fn set_calls(&self, calls: Arc<dyn ServiceCalls>) {
        let _ = self.calls.set(calls);
    }

    pub(crate) fn calls(&self) -> Option<&Arc<dyn ServiceCalls>> {
        self.calls.get()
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

#[cfg(test)]
mod tests;
