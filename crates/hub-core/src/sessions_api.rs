//! `/api/sessions*` and `/api/agents/{id}/existing-sessions`: thin HTTP wrappers around
//! [`Sessions`](crate::sessions::Sessions). Every route sits behind the sign-in gate. Status
//! codes, error codes and messages all come from [`SessionError`].

use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::body::Bytes;
use axum::extract::rejection::{BytesRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use serde::Deserialize;
use serde_json::json;

use crate::body::{object, string_field};
use crate::error::ApiError;
use crate::server::AppState;
use crate::sessions::SessionError;

pub const SESSIONS_PATH: &str = "/api/sessions";
pub const IMPORT_PATH: &str = "/api/sessions/import";
pub const SESSION_PATH: &str = "/api/sessions/{id}";
pub const ITEMS_PATH: &str = "/api/sessions/{id}/items";
pub const EXISTING_PATH: &str = "/api/agents/{id}/existing-sessions";

pub(crate) fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route(SESSIONS_PATH, get(list).post(create))
        // A static segment wins over `{id}`, so this is never taken for a session id.
        .route(IMPORT_PATH, post(import))
        .route(SESSION_PATH, delete(remove))
        .route(ITEMS_PATH, get(items))
        .route(EXISTING_PATH, get(existing))
}

impl AppState {
    /// The response for a failed session request; an internal error is logged under `context`
    /// and answered with the usual 500.
    pub(crate) fn session_error(&self, context: &str, err: SessionError) -> Response {
        match err {
            SessionError::Internal(detail) => self.internal(context, detail).into_response(),
            other => ApiError::new(other.status(), other.code(), other.to_string()).into_response(),
        }
    }
}

/// `?cwd=<folder>` of `GET /api/agents/{id}/existing-sessions`.
#[derive(Deserialize)]
struct CwdQuery {
    cwd: Option<String>,
}

/// `GET /api/sessions`: running sessions first, then newest change first, with the `seq` of the
/// last event the list includes and this run's id (ADR-04-3).
async fn list(State(state): State<Arc<AppState>>) -> Response {
    match state.sessions.list().await {
        Ok((sessions, seq)) => Json(json!({
            "sessions": sessions,
            "seq": seq,
            "run": state.sessions.run(),
        }))
        .into_response(),
        Err(e) => state.session_error("list sessions", e),
    }
}

/// `POST /api/sessions` with `{"agentId": "...", "cwd": "...", "text": "..."}`: starts the
/// agent's CLI in `cwd` and sends it `text`.
async fn create(
    State(state): State<Arc<AppState>>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let fields = object(body).and_then(|body| {
        let agent_id = string_field(&body, "agentId")?.to_string();
        let cwd = string_field(&body, "cwd")?.to_string();
        let text = string_field(&body, "text")?.to_string();
        Ok((agent_id, cwd, text))
    });
    let (agent_id, cwd, text) = match fields {
        Ok(f) => f,
        Err(e) => return e.into_response(),
    };
    match state.sessions.create(&agent_id, &cwd, &text).await {
        Ok(session) => (StatusCode::CREATED, Json(session)).into_response(),
        Err(e) => state.session_error("create session", e),
    }
}

/// `GET /api/sessions/{id}/items`: the conversation, read now from the agent's history.
async fn items(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    match state.sessions.items(&id).await {
        Ok(view) => Json(view).into_response(),
        Err(e) => state.session_error("open session", e),
    }
}

/// `DELETE /api/sessions/{id}`: only takes it off the list; the agent's history is not touched.
async fn remove(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    match state.sessions.delete(&id).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => state.session_error("remove session", e),
    }
}

/// `GET /api/agents/{id}/existing-sessions?cwd=<folder>`. A query that cannot be read, or has no
/// `cwd`, is asked as the empty folder, which `Sessions` refuses as not absolute.
async fn existing(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    query: Result<Query<CwdQuery>, QueryRejection>,
) -> Response {
    let cwd = query.ok().and_then(|Query(q)| q.cwd).unwrap_or_default();
    match state.sessions.existing(&id, &cwd).await {
        Ok(sessions) => Json(json!({ "sessions": sessions })).into_response(),
        Err(e) => state.session_error("existing sessions", e),
    }
}

/// `POST /api/sessions/import` with `{"agentId": "...", "agentSessionId": "...", "cwd": "..."}`.
async fn import(
    State(state): State<Arc<AppState>>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let fields = object(body).and_then(|body| {
        let agent_id = string_field(&body, "agentId")?.to_string();
        let agent_session_id = string_field(&body, "agentSessionId")?.to_string();
        let cwd = string_field(&body, "cwd")?.to_string();
        Ok((agent_id, agent_session_id, cwd))
    });
    let (agent_id, agent_session_id, cwd) = match fields {
        Ok(f) => f,
        Err(e) => return e.into_response(),
    };
    match state
        .sessions
        .import(&agent_id, &agent_session_id, &cwd)
        .await
    {
        Ok(session) => (StatusCode::CREATED, Json(session)).into_response(),
        Err(e) => state.session_error("import session", e),
    }
}
