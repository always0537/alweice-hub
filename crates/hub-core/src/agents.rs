//! `/api/agent-kinds` and `/api/agents*`: thin HTTP wrappers around `hub_agent`. Every route sits
//! behind the sign-in gate. Statuses are checked on each request and never logged.
//!
//! The database connection is shared by every request (sign-in checks included), so it is only
//! held for database work; looking at folders, PATH and CLIs happens on other blocking threads.

use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch};
use hub_agent::registry::{self, Agent, NewAgent, Record};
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
    /// Where agents are looked at; a 500 when the home folder is unknown.
    fn agent_env(&self) -> Result<AgentEnv, Response> {
        let Some(home) = self.config.home.clone() else {
            return Err(self
                .internal("agents", hub_platform::NO_HOME_MESSAGE)
                .into_response());
        };
        Ok(AgentEnv {
            home,
            search_path: self
                .config
                .search_path
                .clone()
                .or_else(|| std::env::var_os("PATH")),
        })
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

    /// Runs `f` on the database.
    async fn with_db<T, F>(&self, context: &str, f: F) -> Result<T, Response>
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

    /// Runs `f` on a blocking thread, away from the database.
    async fn off_db<T, F>(&self, context: &str, f: F) -> Result<T, Response>
    where
        T: Send + 'static,
        F: FnOnce() -> T + Send + 'static,
    {
        tokio::task::spawn_blocking(f)
            .await
            .map_err(|e| self.internal(context, e).into_response())
    }

    /// The records with their statuses checked now.
    async fn show(&self, env: AgentEnv, records: Vec<Record>) -> Result<Vec<Agent>, Response> {
        self.off_db("check agents", move || registry::show(records, &env))
            .await
    }

    async fn show_one(&self, env: AgentEnv, record: Record) -> Result<Agent, Response> {
        let mut shown = self.show(env, vec![record]).await?;
        Ok(shown.remove(0))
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

fn either(result: Result<Response, Response>) -> Response {
    result.unwrap_or_else(|resp| resp)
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
    either(
        async {
            let env = state.agent_env()?;
            let records = state
                .with_db("list agents", |c| registry::records(c))
                .await?;
            let agents = state.show(env, records).await?;
            Ok(Json(json!({ "agents": agents })).into_response())
        }
        .await,
    )
}

/// `GET /api/agents/scan`: runs each CLI's `--version` (in parallel, 5 s each at most).
async fn scan(State(state): State<Arc<AppState>>) -> Response {
    either(
        async {
            let env = state.agent_env()?;
            let found = state
                .off_db("scan", move || {
                    hub_agent::scan(&env, hub_platform::VERSION_TIMEOUT)
                })
                .await?;
            Ok(Json(found).into_response())
        }
        .await,
    )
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
    either(
        async {
            let env = state.agent_env()?;
            let check_env = env.clone();
            let prepared = state
                .off_db("check new agent", move || {
                    registry::prepare(
                        &check_env,
                        NewAgent {
                            kind: &kind,
                            dir: dir.as_deref(),
                            name: &name,
                        },
                    )
                })
                .await?
                .map_err(|e| state.agent_error(e))?;
            let record = state
                .with_db("add agent", move |c| registry::insert(c, &prepared))
                .await?;
            let agent = state.show_one(env, record).await?;
            Ok((StatusCode::CREATED, Json(agent)).into_response())
        }
        .await,
    )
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
    either(
        async {
            let env = state.agent_env()?;
            let record = state
                .with_db("rename agent", move |c| registry::rename(c, &id, &name))
                .await?;
            let agent = state.show_one(env, record).await?;
            Ok(Json(agent).into_response())
        }
        .await,
    )
}

/// `DELETE /api/agents/{id}`: only the row; the agent's folder is not touched.
async fn remove(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    either(
        state
            .with_db("remove agent", move |c| registry::remove(c, &id))
            .await
            .map(|()| StatusCode::NO_CONTENT.into_response()),
    )
}
