//! `/api/services*` (PRD-72), for a browser signed in here only ([`browser_sign_in`]): neither this
//! Hub's token nor another Hub may sign in to a service or out of it, or change what the agents may do
//! there.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Extension, Json, Router};
use hub_base::auth::Auth;
use hub_base::body::{object, string_field};
use hub_base::error::ApiError;
use hub_base::lock::browser_sign_in;
use serde::Deserialize;
use serde_json::json;

use crate::ServicesState;
use crate::errors::{SignInError, over};
use crate::secret::Secret;
use crate::services::{Services, Slot};
use crate::settings::{NotSet, Setting};
use crate::sign_in::Returned;

const SERVICES_PATH: &str = "/api/services";
const REFRESH_PATH: &str = "/api/services/refresh";
const TOOLS_PATH: &str = "/api/services/{id}/tools";
const CONNECT_PATH: &str = "/api/services/{id}/connect";
const CALLBACK_PATH: &str = "/api/services/callback";
const SIGN_IN_PATH: &str = "/api/services/{id}/sign-in";

pub(crate) fn routes() -> Router<ServicesState> {
    Router::new()
        .route(SERVICES_PATH, get(list))
        .route(REFRESH_PATH, post(refresh))
        .route(TOOLS_PATH, put(set_tools))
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

/// `GET /api/services`: `{"services":[…]}`, each a [`ServiceView`](crate::status::ServiceView).
/// Asks none of them.
async fn list(State(state): State<ServicesState>, auth: Option<Extension<Auth>>) -> Response {
    match browser_sign_in(auth) {
        Ok(_) => Json(json!({ "services": state.services.views() })).into_response(),
        Err(refused) => refused,
    }
}

/// `POST /api/services/refresh`: `202 {}`. What is new comes later, with `services.changed`.
async fn refresh(State(state): State<ServicesState>, auth: Option<Extension<Auth>>) -> Response {
    if let Err(refused) = browser_sign_in(auth) {
        return refused;
    }
    state.services.refresh();
    (StatusCode::ACCEPTED, Json(json!({}))).into_response()
}

/// `PUT /api/services/{id}/tools` with `{"set":{"<tool>":"off"|"ask"|"allow",…}}`: all of them or
/// none. The service as [`list`] has it.
async fn set_tools(
    State(state): State<ServicesState>,
    auth: Option<Extension<Auth>>,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let (_, slot) = match asked(&state, auth, &id) {
        Ok(asked) => asked,
        Err(refused) => return refused,
    };
    let set = match read_settings(body) {
        Ok(set) => set,
        Err(e) => return e.into_response(),
    };
    let name = &slot.service.name;
    let refused = match state.services.set_tools(&id, set).await {
        Ok(()) => return Json(slot.view()).into_response(),
        Err(NotSet::NoService) => ApiError::not_found(),
        Err(NotSet::NoTool(tool)) => {
            ApiError::bad_request(format!("{name} has no tool \"{tool}\"."))
        }
        Err(NotSet::Database(e)) => state.services.internal(e),
    };
    refused.into_response()
}

fn read_settings(
    body: Result<Bytes, BytesRejection>,
) -> Result<BTreeMap<String, Setting>, ApiError> {
    let body = object(body)?;
    let set = body.get("set").and_then(|set| set.as_object());
    let set = set.ok_or_else(|| ApiError::bad_request("\"set\" must be an object."))?;
    let setting = |(tool, value)| {
        let setting = Setting::deserialize(value).ok()?;
        Some((String::clone(tool), setting))
    };
    let set: Option<_> = set.iter().map(setting).collect();
    let message = "Each setting must be \"off\", \"ask\" or \"allow\".";
    set.ok_or_else(|| ApiError::bad_request(message))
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
