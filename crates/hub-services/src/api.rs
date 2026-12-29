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
use hub_base::body::{object, string_field};
use hub_base::error::ApiError;
use hub_base::lock::browser_sign_in;
use serde_json::json;

use crate::ServicesState;
use crate::errors::{SignInError, over};
use crate::secret::Secret;
use crate::services::{Services, Slot};
use crate::sign_in::Returned;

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

/// `POST /api/services/callback` with `{"state":"…","code":"…"}` or `{"state":"…","error":"…"}`,
/// the latter with an `errorDescription` perhaps: `{"service":"jira"}`.
async fn callback(
    State(state): State<ServicesState>,
    auth: Option<Extension<Auth>>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let id_hash = match browser_sign_in(auth) {
        Ok(id_hash) => id_hash,
        Err(refused) => return refused,
    };
    let (secret, returned) = match read_callback(body) {
        Ok(read) => read,
        Err(e) => return e.into_response(),
    };
    let services = &state.services;
    let Some((slot, pending)) = services.returned(&secret, &id_hash) else {
        return over().into_response();
    };
    let service = &slot.service;
    match services.finish(&slot, pending, returned).await {
        Ok(()) => Json(json!({ "service": service.id })).into_response(),
        Err(e) => refusal(services, &service.name, e),
    }
}

fn read_callback(body: Result<Bytes, BytesRejection>) -> Result<(String, Returned), ApiError> {
    let body = object(body)?;
    let state = string_field(&body, "state")?.to_string();
    let returned = if body.contains_key("error") {
        let description = body.get("errorDescription").and_then(|v| v.as_str());
        Returned::Error {
            code: string_field(&body, "error")?.to_string(),
            description: description.map(str::to_string),
        }
    } else {
        Returned::Code(Secret(string_field(&body, "code")?.to_string()))
    };
    Ok((state, returned))
}

/// `DELETE /api/services/{id}/sign-in`: `204`, also when nobody is signed in.
async fn sign_out(
    State(state): State<ServicesState>,
    auth: Option<Extension<Auth>>,
    Path(id): Path<String>,
) -> Response {
    let (_, slot) = match asked(&state, auth, &id) {
        Ok(asked) => asked,
        Err(refused) => return refused,
    };
    match state.services.sign_out(&slot).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => state.services.internal(e).into_response(),
    }
}
