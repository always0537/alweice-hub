//! `/api/services*` (PRD-72), for a browser signed in here only ([`browser_sign_in`]): neither this
//! Hub's token nor another Hub may sign in to a service or out of it.

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, post};
use axum::{Extension, Json, Router};
use hub_base::auth::Auth;
use hub_base::body::object;
use hub_base::error::ApiError;
use hub_base::lock::browser_sign_in;
use serde_json::json;

use crate::ServicesState;
use crate::errors::SignInError;
use crate::services::{Services, Slot};

const CONNECT_PATH: &str = "/api/services/{id}/connect";
const CALLBACK_PATH: &str = "/api/services/callback";
const SIGN_IN_PATH: &str = "/api/services/{id}/sign-in";

pub(crate) fn routes() -> Router<ServicesState> {
    Router::new()
        .route(CONNECT_PATH, post(connect))
        .route(CALLBACK_PATH, post(callback))
        .route(SIGN_IN_PATH, delete(sign_out))
}

/// The browser's sign-in and the service named `id`.
fn asked(
    state: &ServicesState,
    auth: Option<Extension<Auth>>,
    id: &str,
) -> Result<(String, Arc<Slot>), Response> {
    let id_hash = browser_sign_in(auth)?;
    match state.services.slot(id) {
        Some(slot) => Ok((id_hash, slot)),
        None => Err(ApiError::not_found().into_response()),
    }
}

fn refusal(services: &Services, name: &str, error: SignInError) -> Response {
    match error {
        SignInError::Database(e) => services.internal(e),
        error => error.answer(name),
    }
    .into_response()
}

/// `POST /api/services/{id}/connect` with `{}`: `{"url":"…"}`, the service's sign-in page.
async fn connect(
    State(state): State<ServicesState>,
    auth: Option<Extension<Auth>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let (id_hash, slot) = match asked(&state, auth, &id) {
        Ok(asked) => asked,
        Err(refused) => return refused,
    };
    if let Err(e) = object(body) {
        return e.into_response();
    }
    let name = &slot.service.name;
    // The request checks let one without it pass, as the CLI sends none.
    let origin = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok());
    let Some(origin) = origin else {
        return refusal(&state.services, name, SignInError::NoOrigin);
    };
    match state.services.connect(&slot, origin, id_hash).await {
        Ok(url) => Json(json!({ "url": url })).into_response(),
        Err(e) => refusal(&state.services, name, e),
    }
}

async fn callback(auth: Option<Extension<Auth>>) -> Response {
    match browser_sign_in(auth) {
        Ok(_) => ApiError::not_found().into_response(),
        Err(refused) => refused,
    }
}

async fn sign_out(
    State(state): State<ServicesState>,
    auth: Option<Extension<Auth>>,
    Path(id): Path<String>,
) -> Response {
    match asked(&state, auth, &id) {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(refused) => refused,
    }
}
