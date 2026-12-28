//! `/api/agents/sign-ins` and `/api/agents/{id}/sign-in*` (PRD-45): thin HTTP wrappers around
//! [`super::SignIns`], for a browser only ([`allow_browser`]): their answers hold the link and
//! the code. For the same reason they are never cached.

use std::path::PathBuf;

use axum::body::Bytes;
use axum::extract::rejection::{BytesRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use hub_agent_base::Status;
use hub_agent_base::registry::{self, Record};
use serde::Deserialize;
use serde_json::json;
use tower_http::set_header::SetResponseHeaderLayer;

use super::{Account, SignInView, Stopping};
use crate::SessionsState;
use crate::errors::{cannot_sign_in, sign_in_changed};
use crate::sessions::SessionError;
use hub_base::auth::{Auth, allow_browser};
use hub_base::body::{object, string_field};
use hub_base::error::ApiError;

pub(crate) const LIST_PATH: &str = "/api/agents/sign-ins";
pub(crate) const SIGN_IN_PATH: &str = "/api/agents/{id}/sign-in";
pub(crate) const CODE_PATH: &str = "/api/agents/{id}/sign-in/code";

/// The longest code taken, in characters.
const CODE_CHARS: usize = 4096;

pub(crate) fn routes() -> Router<SessionsState> {
    Router::new()
        .route(LIST_PATH, get(list))
        .route(SIGN_IN_PATH, post(start).delete(cancel))
        .route(CODE_PATH, post(send_code))
        .layer(SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-store"),
        ))
}

/// `GET /api/agents/sign-ins`: `{"run":"…","signIns":[…]}`. By `run` the web app tells a
/// sign-in that is gone because the core started again.
async fn list(
    State(state): State<SessionsState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
) -> Response {
    if let Err(e) = allow_browser(auth.as_deref(), &headers) {
        return e.into_response();
    }
    Json(json!({ "run": state.sessions.run(), "signIns": state.sign_ins.list() })).into_response()
}

/// `POST /api/agents/{id}/sign-in` with `{}`: the new sign-in, or the one that goes on.
async fn start(
    State(state): State<SessionsState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if let Err(e) = allow_browser(auth.as_deref(), &headers).and_then(|()| object(body)) {
        return e.into_response();
    }
    // In a task of its own: a browser that goes away must not keep it from looking at the agent
    // again at the end.
    let task = {
        let state = state.clone();
        tokio::spawn(async move { start_now(&state, &id).await })
    };
    match task.await {
        Ok(Ok(view)) => Json(view).into_response(),
        Ok(Err(refused)) => refused,
        Err(e) => state.internal("sign in", e).into_response(),
    }
}

async fn start_now(state: &SessionsState, id: &str) -> Result<SignInView, Response> {
    let env = state.agent_env()?;
    let record = read_agent(state, id).await?;
    if let Some(running) = state.sign_ins.running(id) {
        return Ok(running);
    }
    let agent = state.show_one(env.clone(), record.clone()).await?;
    let kind = match agent.status {
        Status::Ok | Status::NotSignedIn => state.kinds.find(&record.kind),
        Status::CliNotFound | Status::DirMissing => None,
    };
    let Some(kind) = kind else {
        return Err(cannot_sign_in(agent.hint.unwrap_or_default()).into_response());
    };
    let account = Account {
        agent_id: id.to_string(),
        kind,
        env,
        dir: record.dir.map(PathBuf::from),
    };
    let view = state
        .sign_ins
        .start(account)
        .map_err(|Stopping| state.session_error("sign in", SessionError::ShuttingDown))?;
    // Removed since it was read: removing it found no sign-in to end.
    if let Err(gone) = read_agent(state, id).await {
        state.sign_ins.forget(id);
        return Err(gone);
    }
    Ok(view)
}

async fn read_agent(state: &SessionsState, id: &str) -> Result<Record, Response> {
    let id = id.to_string();
    state
        .with_db("read agent", move |c| registry::record(c, &id))
        .await
}

/// `POST /api/agents/{id}/sign-in/code` with `{"attempt":"…","code":"…"}`.
async fn send_code(
    State(state): State<SessionsState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let (attempt, code) = match allow_browser(auth.as_deref(), &headers).and_then(|()| parse(body))
    {
        Ok(fields) => fields,
        Err(e) => return e.into_response(),
    };
    match state.sign_ins.send_code(&id, &attempt, code) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(super::Changed) => sign_in_changed().into_response(),
    }
}

/// The attempt and the code, without the whitespace around it. No control character: a line
/// end in it would hand the CLI a second line.
fn parse(body: Result<Bytes, BytesRejection>) -> Result<(String, String), ApiError> {
    let body = object(body)?;
    let attempt = string_field(&body, "attempt")?.to_string();
    let code = string_field(&body, "code")?.trim();
    if code.is_empty() || code.chars().count() > CODE_CHARS || code.contains(char::is_control) {
        return Err(ApiError::bad_request(format!(
            "\"code\" must be one line of 1 to {CODE_CHARS} characters."
        )));
    }
    Ok((attempt, code.to_string()))
}

#[derive(Deserialize)]
struct CancelQuery {
    attempt: String,
}

/// `DELETE /api/agents/{id}/sign-in?attempt=…`: 204 too when there is nothing to cancel.
async fn cancel(
    State(state): State<SessionsState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    query: Result<Query<CancelQuery>, QueryRejection>,
) -> Response {
    if let Err(e) = allow_browser(auth.as_deref(), &headers) {
        return e.into_response();
    }
    let Ok(Query(query)) = query else {
        return ApiError::bad_request("\"attempt\" is missing.").into_response();
    };
    state.sign_ins.cancel(&id, &query.attempt);
    StatusCode::NO_CONTENT.into_response()
}
