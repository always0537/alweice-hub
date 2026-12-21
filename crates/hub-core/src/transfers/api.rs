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
use serde_json::{Value, json};
use tower_http::set_header::SetResponseHeaderLayer;

use crate::auth::Auth;
use crate::error::ApiError;
use crate::lock::browser_sign_in;
use crate::server::AppState;

pub(crate) const TRANSFERS_PATH: &str = "/api/transfers";
pub(crate) const PLAN_PATH: &str = "/api/transfers/plan";
pub(crate) const CLEAR_PATH: &str = "/api/transfers/clear";
pub(crate) const CANCEL_PATH: &str = "/api/transfers/{id}/cancel";
pub(crate) const RESULTS_PATH: &str = "/api/transfers/{id}/results";

pub(crate) fn routes() -> Router<Arc<AppState>> {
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

/// `POST /api/transfers/plan`.
async fn plan(
    State(_state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    _body: Result<Bytes, BytesRejection>,
) -> Response {
    if let Err(resp) = browser_sign_in(auth) {
        return resp;
    }
    answer(Err(ApiError::plan_gone()))
}

/// `POST /api/transfers`: starts a planned transfer.
async fn start(
    State(_state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    _body: Result<Bytes, BytesRejection>,
) -> Response {
    if let Err(resp) = browser_sign_in(auth) {
        return resp;
    }
    answer(Err(ApiError::plan_gone()))
}

/// `GET /api/transfers`: `{"transfers": [...]}`, the newest first.
async fn list(State(_state): State<Arc<AppState>>, auth: Option<Extension<Auth>>) -> Response {
    if let Err(resp) = browser_sign_in(auth) {
        return resp;
    }
    answer(Ok(json!({ "transfers": [] })))
}

/// `POST /api/transfers/{id}/cancel`.
async fn cancel(
    State(_state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    UrlPath(_id): UrlPath<String>,
) -> Response {
    if let Err(resp) = browser_sign_in(auth) {
        return resp;
    }
    answer(Err(ApiError::transfer_not_found()))
}

/// `POST /api/transfers/clear`: drops every transfer that ended.
async fn clear(State(_state): State<Arc<AppState>>, auth: Option<Extension<Auth>>) -> Response {
    if let Err(resp) = browser_sign_in(auth) {
        return resp;
    }
    answer(Ok(json!({ "cleared": [] })))
}

/// `GET /api/transfers/{id}/results`: the items that failed or got another name.
async fn results(
    State(_state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    UrlPath(_id): UrlPath<String>,
) -> Response {
    if let Err(resp) = browser_sign_in(auth) {
        return resp;
    }
    answer(Err(ApiError::transfer_not_found()))
}
