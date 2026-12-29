//! `/api/transfers` (I11): this machine's queue of transfers, for a signed-in browser only. A
//! token, even with the forwarding's `x-alweice-via: browser` added, is turned away: this core
//! does not strip that header from what comes in, so any program holding the token could add it
//! and start a transfer (PRD-39 acceptance 11). The routes are never forwarded to another
//! machine either: each machine's queue is its own.

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Path as UrlPath, State};
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use hub_base::auth::Auth;
use hub_base::error::ApiError;
use hub_base::lock::browser_sign_in;
use hub_files::manage::conflicts::parse_answers;
use hub_machines::machines::MachineId;
use serde_json::{Value, json};
use tower_http::set_header::SetResponseHeaderLayer;

use super::plan::{self, Env};
use crate::state::TransfersInner;

pub(crate) const TRANSFERS_PATH: &str = "/api/transfers";
pub(crate) const PLAN_PATH: &str = "/api/transfers/plan";
pub(crate) const CLEAR_PATH: &str = "/api/transfers/clear";
pub(crate) const CANCEL_PATH: &str = "/api/transfers/{id}/cancel";
pub(crate) const RESULTS_PATH: &str = "/api/transfers/{id}/results";

pub fn routes() -> Router<Arc<TransfersInner>> {
    Router::new()
        .route(TRANSFERS_PATH, get(list).post(start))
        .route(PLAN_PATH, post(plan))
        .route(CLEAR_PATH, post(clear))
        .route(CANCEL_PATH, post(cancel))
        .route(RESULTS_PATH, get(results))
        .layer(SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-store"),
        ))
}

fn answer(result: Result<Value, ApiError>) -> Response {
    match result {
        Ok(body) => Json(body).into_response(),
        Err(e) => e.into_response(),
    }
}

/// `POST /api/transfers/plan`: one batch of a plan. No time limit: walking many files takes a
/// while, and the browser waits for it.
async fn plan(
    State(state): State<Arc<TransfersInner>>,
    auth: Option<Extension<Auth>>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if let Err(resp) = browser_sign_in(auth) {
        return resp;
    }
    let body = match hub_base::body::object(body) {
        Ok(body) => body,
        Err(e) => return e.into_response(),
    };
    let machines = state.machines.clone();
    let machine = move |m: &MachineId| machines.get(m).map(|view| (view, machines.is_updating(m)));
    let internal = |context: &str, e: String| state.internal(context, e);
    let env = Env {
        sides: &**state.transfers.sides(),
        db: &state.db,
        home: state.home.as_deref(),
        machine: &machine,
        local_windows: hub_platform::host_os() == hub_platform::HostOs::Windows,
        now: state.clock.now(),
        internal: &internal,
    };
    answer(plan::post(&env, state.transfers.plans(), &body).await)
}

/// `POST /api/transfers` with `{"plan", "answers"?, "noTrash"?}`: starts a planned transfer.
async fn start(
    State(state): State<Arc<TransfersInner>>,
    auth: Option<Extension<Auth>>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if let Err(resp) = browser_sign_in(auth) {
        return resp;
    }
    let started = async {
        let body = hub_base::body::object(body)?;
        let plan = hub_base::body::string_field(&body, "plan")?;
        let answers = match body.get("answers") {
            None => Default::default(),
            Some(v) => parse_answers(v)?,
        };
        let no_trash = match body.get("noTrash") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(s.as_str()),
            Some(_) => return Err(ApiError::bad_request("\"noTrash\" must be delete or keep.")),
        };
        state.transfers.start(plan, &answers, no_trash).await
    };
    answer(started.await)
}

/// `GET /api/transfers`: `{"transfers": [...]}`, the newest first.
async fn list(State(state): State<Arc<TransfersInner>>, auth: Option<Extension<Auth>>) -> Response {
    if let Err(resp) = browser_sign_in(auth) {
        return resp;
    }
    answer(
        state
            .transfers
            .list()
            .await
            .map(|transfers| json!({ "transfers": transfers })),
    )
}

/// `POST /api/transfers/{id}/cancel`: `{"transfer"}` once it stopped.
async fn cancel(
    State(state): State<Arc<TransfersInner>>,
    auth: Option<Extension<Auth>>,
    UrlPath(id): UrlPath<String>,
) -> Response {
    if let Err(resp) = browser_sign_in(auth) {
        return resp;
    }
    answer(state.transfers.cancel(&id).await)
}

/// `POST /api/transfers/clear`: drops every transfer that ended.
async fn clear(
    State(state): State<Arc<TransfersInner>>,
    auth: Option<Extension<Auth>>,
) -> Response {
    if let Err(resp) = browser_sign_in(auth) {
        return resp;
    }
    answer(
        state
            .transfers
            .clear()
            .await
            .map(|cleared| json!({ "cleared": cleared })),
    )
}

/// `GET /api/transfers/{id}/results`: the items that failed or got another name.
async fn results(
    State(state): State<Arc<TransfersInner>>,
    auth: Option<Extension<Auth>>,
    UrlPath(id): UrlPath<String>,
) -> Response {
    if let Err(resp) = browser_sign_in(auth) {
        return resp;
    }
    answer(state.transfers.results(&id).await)
}
