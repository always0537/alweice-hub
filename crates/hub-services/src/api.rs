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
use serde_json::{Map, Value, json};

use crate::ServicesState;
use crate::accounts::Described;
use crate::app::{EnteredApp, valid_client_id, valid_client_secret};
use crate::errors::{SignInError, conflict, over};
use crate::secret::Secret;
use crate::service::Service;
use crate::services::{Services, Slot, lock};
use crate::settings::{NotSet, Setting, Switch};
use crate::sign_in::Returned;

const SERVICES_PATH: &str = "/api/services";
const REFRESH_PATH: &str = "/api/services/refresh";
const ACCOUNTS_PATH: &str = "/api/services/accounts";
const ACCOUNT_PATH: &str = "/api/services/accounts/{id}";
const TOOLS_PATH: &str = "/api/services/accounts/{id}/tools";
const SWITCHES_PATH: &str = "/api/services/accounts/{id}/switches";
const APP_PATH: &str = "/api/services/accounts/{id}/app";
const CONNECT_PATH: &str = "/api/services/accounts/{id}/connect";
const CALLBACK_PATH: &str = "/api/services/callback";
const SIGN_IN_PATH: &str = "/api/services/accounts/{id}/sign-in";

const ID_CHARS: usize = 4096;

pub(crate) fn routes() -> Router<ServicesState> {
    Router::new()
        .route(SERVICES_PATH, get(list))
        .route(REFRESH_PATH, post(refresh))
        .route(ACCOUNTS_PATH, post(add))
        .route(ACCOUNT_PATH, put(describe).delete(remove))
        .route(TOOLS_PATH, put(set_tools))
        .route(SWITCHES_PATH, put(set_switch))
        .route(APP_PATH, put(set_app))
        .route(CONNECT_PATH, post(connect))
        .route(CALLBACK_PATH, post(callback))
        .route(SIGN_IN_PATH, delete(sign_out))
}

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

async fn list(State(state): State<ServicesState>, auth: Option<Extension<Auth>>) -> Response {
    match browser_sign_in(auth) {
        Ok(_) => Json(json!({ "services": state.services.views() })).into_response(),
        Err(refused) => refused,
    }
}

async fn refresh(State(state): State<ServicesState>, auth: Option<Extension<Auth>>) -> Response {
    if let Err(refused) = browser_sign_in(auth) {
        return refused;
    }
    state.services.refresh();
    (StatusCode::ACCEPTED, Json(json!({}))).into_response()
}

async fn add(
    State(state): State<ServicesState>,
    auth: Option<Extension<Auth>>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if let Err(refused) = browser_sign_in(auth) {
        return refused;
    }
    let services = &state.services;
    let (first, described) = match read_new(services, body) {
        Ok(read) => read,
        Err(e) => return e.into_response(),
    };
    let Service { id, name, .. } = &first.service;
    match services.add_account(id, described).await {
        Ok(slot) => (StatusCode::CREATED, Json(slot.view())).into_response(),
        Err(why) => not_set(services, name, why),
    }
}

fn read_new(
    services: &Services,
    body: Result<Bytes, BytesRejection>,
) -> Result<(Arc<Slot>, Described), ApiError> {
    let body = object(body)?;
    let first = services.first_slot(string_field(&body, "service")?);
    let first = first.ok_or_else(ApiError::not_found)?;
    Ok((first, read_described(&body)?))
}

fn read_described(body: &Map<String, Value>) -> Result<Described, ApiError> {
    Described::valid(string_field(body, "name")?, string_field(body, "about")?)
}

async fn describe(
    State(state): State<ServicesState>,
    auth: Option<Extension<Auth>>,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let (_, slot) = match asked(&state, auth, &id) {
        Ok(asked) => asked,
        Err(refused) => return refused,
    };
    let described = match object(body).and_then(|body| read_described(&body)) {
        Ok(described) => described,
        Err(e) => return e.into_response(),
    };
    let done = state.services.describe_account(&slot, described).await;
    now_set(&state.services, &slot, done)
}

async fn remove(
    State(state): State<ServicesState>,
    auth: Option<Extension<Auth>>,
    Path(id): Path<String>,
) -> Response {
    if let Err(refused) = browser_sign_in(auth) {
        return refused;
    }
    let services = &state.services;
    let Some(slot) = services.slot(&id) else {
        return StatusCode::NO_CONTENT.into_response();
    };
    match services.remove_account(&slot).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(NotSet::Connected) => {
            let name = lock(&slot.known).account.name.clone();
            conflict(format!("Disconnect {name} first.")).into_response()
        }
        Err(why) => not_set(services, &slot.service.name, why),
    }
}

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
    let done = state.services.set_tools(&slot.id, set).await;
    now_set(&state.services, &slot, done)
}

fn now_set(services: &Services, slot: &Slot, done: Result<(), NotSet>) -> Response {
    match done {
        Ok(()) => Json(slot.view()).into_response(),
        Err(why) => not_set(services, &slot.service.name, why),
    }
}

fn not_set(services: &Services, name: &str, why: NotSet) -> Response {
    let refused = match why {
        NotSet::NoAccount => ApiError::not_found(),
        NotSet::NoTool(tool) => ApiError::bad_request(format!("{name} has no tool \"{tool}\".")),
        NotSet::SameName => conflict(format!("Another account of {name} has this name.")),
        NotSet::LastAccount => conflict(format!("{name} needs at least one account.")),
        NotSet::Connected => conflict(format!("Disconnect {name} first.")),
        NotSet::NoClientSecret => ApiError::bad_request("Enter the client secret too."),
        NotSet::Database(e) => services.internal(e),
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

async fn set_switch(
    State(state): State<ServicesState>,
    auth: Option<Extension<Auth>>,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let (_, slot) = match asked(&state, auth, &id) {
        Ok(asked) => asked,
        Err(refused) => return refused,
    };
    let (machine, switch) = match read_switch(body) {
        Ok(read) => read,
        Err(e) => return e.into_response(),
    };
    let done = state.services.set_switch(&slot.id, machine, switch).await;
    now_set(&state.services, &slot, done)
}

fn read_switch(body: Result<Bytes, BytesRejection>) -> Result<(String, Switch), ApiError> {
    let body = object(body)?;
    let machine = id_field(&body, "machine")?;
    let on = body.get("on");
    let of_project = body.contains_key("project") || body.contains_key("kind");
    let switch = match (body.contains_key("agent"), of_project) {
        (true, false) => Switch::Agent {
            agent: id_field(&body, "agent")?,
            on: on
                .and_then(Value::as_bool)
                .ok_or_else(|| ApiError::bad_request("\"on\" must be true or false."))?,
        },
        (false, true) => Switch::Project {
            project: id_field(&body, "project")?,
            kind: id_field(&body, "kind")?,
            on: match on {
                Some(Value::Null) => None,
                Some(Value::Bool(on)) => Some(*on),
                _ => {
                    let message = "\"on\" must be true, false or null.";
                    return Err(ApiError::bad_request(message));
                }
            },
        },
        _ => {
            let message = "Give either \"agent\", or \"project\" and \"kind\".";
            return Err(ApiError::bad_request(message));
        }
    };
    Ok((machine, switch))
}

fn id_field(body: &Map<String, Value>, key: &str) -> Result<String, ApiError> {
    let id = string_field(body, key)?;
    if id.is_empty() || id.chars().count() > ID_CHARS {
        let message = format!("\"{key}\" must have 1 to {ID_CHARS} characters.");
        return Err(ApiError::bad_request(message));
    }
    Ok(id.to_string())
}

async fn set_app(
    State(state): State<ServicesState>,
    auth: Option<Extension<Auth>>,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let (_, slot) = match asked(&state, auth, &id) {
        Ok(asked) => asked,
        Err(refused) => return refused,
    };
    if !slot.needs_app() {
        return ApiError::not_found().into_response();
    }
    let entered = match read_app(body, &slot) {
        Ok(entered) => entered,
        Err(e) => return e.into_response(),
    };
    let done = state.services.set_app(&slot, entered).await;
    now_set(&state.services, &slot, done)
}

fn read_app(body: Result<Bytes, BytesRejection>, slot: &Slot) -> Result<EnteredApp, ApiError> {
    const SECRET: &str = "clientSecret";
    let body = object(body)?;
    let client_id = valid_client_id(string_field(&body, "clientId")?)?;
    let has_secret = body.contains_key(SECRET);
    if has_secret && !slot.needs_app_secret() {
        let name = &slot.service.name;
        return Err(ApiError::bad_request(format!(
            "{name} has no client secret here."
        )));
    }
    let client_secret = has_secret
        .then(|| valid_client_secret(string_field(&body, SECRET)?))
        .transpose()?;
    Ok(EnteredApp {
        client_id,
        client_secret,
    })
}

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
    let origin = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok());
    let Some(origin) = origin else {
        return refusal(&state.services, name, SignInError::NoOrigin);
    };
    match state.services.connect(&slot, origin, id_hash).await {
        Ok(url) => Json(json!({ "url": url })).into_response(),
        Err(e) => refusal(&state.services, name, e),
    }
}

async fn callback(
    State(state): State<ServicesState>,
    auth: Option<Extension<Auth>>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let id_hash = match browser_sign_in(auth) {
        Ok(id_hash) => id_hash,
        Err(refused) => return refused,
    };
    let Callback {
        state: secret,
        issuer,
        returned,
    } = match read_callback(body) {
        Ok(read) => read,
        Err(e) => return e.into_response(),
    };
    let services = &state.services;
    let Some((slot, pending)) = services.returned(&secret, &id_hash) else {
        return over().into_response();
    };
    let service = &slot.service;
    let finished = services.finish(&slot, pending, issuer.as_deref(), returned);
    match finished.await {
        Ok(()) => Json(json!({ "service": service.id, "account": slot.id })).into_response(),
        Err(e) => refusal(services, &service.name, e),
    }
}

struct Callback {
    state: String,
    issuer: Option<String>,
    returned: Returned,
}

fn read_callback(body: Result<Bytes, BytesRejection>) -> Result<Callback, ApiError> {
    const ISSUER: &str = "iss";
    let body = object(body)?;
    let state = string_field(&body, "state")?.to_string();
    let issuer = body
        .contains_key(ISSUER)
        .then(|| string_field(&body, ISSUER).map(str::to_string))
        .transpose()?;
    let returned = if body.contains_key("error") {
        let description = body.get("errorDescription").and_then(|v| v.as_str());
        Returned::Error {
            code: string_field(&body, "error")?.to_string(),
            description: description.map(str::to_string),
        }
    } else {
        Returned::Code(Secret(string_field(&body, "code")?.to_string()))
    };
    Ok(Callback {
        state,
        issuer,
        returned,
    })
}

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

#[cfg(test)]
mod tests;
