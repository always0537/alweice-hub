//! `/api/agent-kinds` and `/api/agents*`: thin HTTP wrappers around `hub_agent`. Every route sits
//! behind the sign-in gate. Statuses are checked on each request and never logged.

use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch};
use hub_agent::registry::{self, NewAgent};
use hub_agent::{AgentEnv, AgentError, ErrorClass, adapters};
use serde_json::{Map, Value, json};

use crate::error::ApiError;
use crate::server::AppState;

pub const KINDS_PATH: &str = "/api/agent-kinds";
pub const AGENTS_PATH: &str = "/api/agents";
pub const SCAN_PATH: &str = "/api/agents/scan";
pub const AGENT_PATH: &str = "/api/agents/{id}";

pub(crate) fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route(KINDS_PATH, get(kinds))
        .route(AGENTS_PATH, get(list).post(add))
        .route(SCAN_PATH, get(scan))
        .route(AGENT_PATH, patch(rename).delete(remove))
}

impl AppState {
    fn agent_env(&self) -> AgentEnv {
        AgentEnv {
            home: self.config.home.clone(),
            search_path: self
                .config
                .search_path
                .clone()
                .or_else(|| std::env::var_os("PATH")),
        }
    }

    fn agent_error(&self, err: AgentError) -> Response {
        let status = match err.class() {
            ErrorClass::BadRequest => StatusCode::BAD_REQUEST,
            ErrorClass::Conflict => StatusCode::CONFLICT,
            ErrorClass::NotFound => StatusCode::NOT_FOUND,
            ErrorClass::Internal => return self.internal("agents", err).into_response(),
        };
        ApiError::new(status, err.code(), err.to_string()).into_response()
    }

    /// Runs `f` on the database and turns both kinds of failure into the answer to send.
    async fn agents_call<T, F>(&self, context: &str, f: F) -> Result<T, Response>
    where
        T: Send + 'static,
        F: FnOnce(&mut rusqlite::Connection) -> Result<T, AgentError> + Send + 'static,
    {
        match self.db.call(move |c| Ok(f(c))).await {
            Err(e) => Err(self.internal(context, e).into_response()),
            Ok(Err(e)) => Err(self.agent_error(e)),
            Ok(Ok(v)) => Ok(v),
        }
    }
}

/// The body as a JSON object, or the 4xx to send.
fn object(body: Result<Bytes, BytesRejection>) -> Result<Map<String, Value>, ApiError> {
    let body = body.map_err(|e| {
        if e.status() == StatusCode::PAYLOAD_TOO_LARGE {
            ApiError::payload_too_large()
        } else {
            ApiError::bad_request("Could not read the request body.")
        }
    })?;
    match serde_json::from_slice(&body) {
        Ok(Value::Object(map)) => Ok(map),
        _ => Err(ApiError::bad_request("The body must be a JSON object.")),
    }
}

fn string_field<'a>(body: &'a Map<String, Value>, key: &str) -> Result<&'a str, ApiError> {
    body.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| ApiError::bad_request(format!("\"{key}\" must be a string.")))
}

/// `GET /api/agent-kinds`.
async fn kinds() -> Response {
    let kinds: Vec<Value> = adapters::ALL
        .iter()
        .map(|k| {
            json!({
                "kind": k.kind(),
                "kindName": k.kind_name(),
                "customDir": k.custom_dir().is_some(),
            })
        })
        .collect();
    Json(json!({ "kinds": kinds })).into_response()
}

/// `GET /api/agents`.
async fn list(State(state): State<Arc<AppState>>) -> Response {
    let env = state.agent_env();
    match state
        .agents_call("list agents", move |c| registry::list(c, &env))
        .await
    {
        Ok(agents) => Json(json!({ "agents": agents })).into_response(),
        Err(resp) => resp,
    }
}

/// `GET /api/agents/scan`: runs each CLI's `--version` (in parallel, 5 s each at most).
async fn scan(State(state): State<Arc<AppState>>) -> Response {
    let env = state.agent_env();
    let result =
        tokio::task::spawn_blocking(move || hub_agent::scan(&env, hub_platform::VERSION_TIMEOUT))
            .await;
    match result {
        Ok(found) => Json(found).into_response(),
        Err(e) => state.internal("scan", e).into_response(),
    }
}

/// `POST /api/agents` with `{"kind": "...", "dir": null | "...", "name": "..."}`.
async fn add(State(state): State<Arc<AppState>>, body: Result<Bytes, BytesRejection>) -> Response {
    let fields = object(body).and_then(|body| {
        let kind = string_field(&body, "kind")?.to_string();
        let name = string_field(&body, "name")?.to_string();
        let dir = match body.get("dir") {
            Some(Value::Null) => None,
            Some(Value::String(d)) => Some(d.clone()),
            _ => return Err(ApiError::bad_request("\"dir\" must be a string or null.")),
        };
        Ok((kind, dir, name))
    });
    let (kind, dir, name) = match fields {
        Ok(f) => f,
        Err(e) => return e.into_response(),
    };
    let env = state.agent_env();
    let added = state
        .agents_call("add agent", move |c| {
            registry::add(
                c,
                &env,
                NewAgent {
                    kind: &kind,
                    dir: dir.as_deref(),
                    name: &name,
                },
            )
        })
        .await;
    match added {
        Ok(agent) => (StatusCode::CREATED, Json(agent)).into_response(),
        Err(resp) => resp,
    }
}

/// `PATCH /api/agents/{id}` with `{"name": "..."}`.
async fn rename(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let name = match object(body).and_then(|b| Ok(string_field(&b, "name")?.to_string())) {
        Ok(n) => n,
        Err(e) => return e.into_response(),
    };
    let env = state.agent_env();
    match state
        .agents_call("rename agent", move |c| {
            registry::rename(c, &env, &id, &name)
        })
        .await
    {
        Ok(agent) => Json(agent).into_response(),
        Err(resp) => resp,
    }
}

/// `DELETE /api/agents/{id}`: only the row; the agent's folder is not touched.
async fn remove(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    match state
        .agents_call("remove agent", move |c| registry::remove(c, &id))
        .await
    {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(resp) => resp,
    }
}
