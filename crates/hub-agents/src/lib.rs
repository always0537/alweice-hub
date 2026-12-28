//! `/api/agent-kinds` and `/api/agents*`: thin HTTP wrappers around `hub_agent_base`. Every route
//! sits behind the sign-in gate. Statuses are checked on each request and never logged.
//! [`assemble`] makes the part.
//!
//! The database connection is shared by every request (sign-in checks included), so it is only
//! held for database work; looking at folders, PATH and CLIs happens on other blocking threads.

mod changes;
#[cfg(any(test, feature = "testing"))]
pub mod testing;

use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::Router;
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, put};
use hub_agent_base::registry::{self, Agent, NewAgent, Record};
use hub_agent_base::session::AgentCtx;
use hub_agent_base::{AgentEnv, AgentError, AgentKind, ErrorClass, Kinds};
use hub_base::body::{object, string_field};
use hub_base::error::{ApiError, internal};
use hub_base::log::Log;
use hub_base::paths::PathRule;
use hub_base::store::Migration;
use hub_base::{Db, Part, PartEnv};
use serde_json::{Value, json};

pub use changes::{AgentChanges, ChangeError};

pub const KINDS_PATH: &str = "/api/agent-kinds";
pub const AGENTS_PATH: &str = "/api/agents";
pub const SCAN_PATH: &str = "/api/agents/scan";
pub const AGENT_PATH: &str = "/api/agents/{id}";
pub const DEFAULT_PATH: &str = "/api/agents/default";
pub const ACCOUNT_PATH: &str = "/api/agents/{id}/account";

/// A stuck read (a hung network drive, say) must not keep the usage panel waiting.
const ACCOUNT_TIMEOUT: Duration = Duration::from_secs(10);

/// See `migrations/README.md`.
pub const MIGRATIONS: &[Migration] = &[Migration {
    number: 5,
    sql: include_str!("../migrations/0005_default_agent.sql"),
}];

/// The rules of this part's paths: none differs from the default.
pub fn rules() -> Vec<PathRule> {
    Vec::new()
}

pub type Hooks = ();

/// What this part needs of others.
pub struct Deps {
    pub kinds: Kinds,
    /// Where agents are looked at; `None` when the home folder is unknown.
    pub agent_env: Option<AgentEnv>,
    pub changes: Arc<dyn AgentChanges>,
}

/// Makes the part; it has no background work.
pub async fn assemble(
    env: &PartEnv,
    deps: Deps,
    _hooks: Hooks,
) -> Result<Part<AgentsState>, String> {
    let state = AgentsState {
        db: env.db.clone(),
        log: env.log.clone(),
        kinds: deps.kinds,
        agent_env: deps.agent_env,
        changes: deps.changes,
    };
    Ok(Part {
        router: routes().with_state(state.clone()),
        state,
        stop: Box::new(|| Box::pin(async {})),
    })
}

fn routes() -> Router<AgentsState> {
    Router::new()
        .route(KINDS_PATH, get(kinds))
        .route(AGENTS_PATH, get(list).post(add))
        .route(SCAN_PATH, get(scan))
        .route(DEFAULT_PATH, put(set_default))
        .route(AGENT_PATH, patch(rename).delete(remove))
        .route(ACCOUNT_PATH, get(account))
}

#[derive(Clone)]
pub struct AgentsState {
    db: Db,
    log: Log,
    kinds: Kinds,
    agent_env: Option<AgentEnv>,
    changes: Arc<dyn AgentChanges>,
}

impl AgentsState {
    /// Logs what went wrong and returns the 500 to send. `context` and `err` must not hold
    /// secrets.
    fn internal(&self, context: &str, err: impl std::fmt::Display) -> Response {
        internal(&self.log, context, err).into_response()
    }

    /// Where agents are looked at; a 500 when the home folder is unknown.
    pub fn agent_env(&self) -> Result<AgentEnv, Response> {
        self.agent_env
            .clone()
            .ok_or_else(|| self.internal("agents", hub_platform::NO_HOME_MESSAGE))
    }

    fn agent_error(&self, err: AgentError) -> Response {
        let status = match err.class() {
            ErrorClass::BadRequest => StatusCode::BAD_REQUEST,
            ErrorClass::Conflict => StatusCode::CONFLICT,
            ErrorClass::NotFound => StatusCode::NOT_FOUND,
            ErrorClass::Internal => return self.internal("agents", err),
        };
        ApiError::new(status, err.code(), err.to_string()).into_response()
    }

    fn change_error(&self, context: &str, err: ChangeError) -> Response {
        match err {
            ChangeError::Refused {
                status,
                code,
                message,
            } => ApiError::new(status, code, message).into_response(),
            ChangeError::Internal(detail) => self.internal(context, detail),
        }
    }

    /// Runs `f` on the database.
    pub async fn with_db<T, F>(&self, context: &str, f: F) -> Result<T, Response>
    where
        T: Send + 'static,
        F: FnOnce(&mut rusqlite::Connection) -> Result<T, AgentError> + Send + 'static,
    {
        match self.db.call(move |c| Ok(f(c))).await {
            Err(e) => Err(self.internal(context, e)),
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
            .map_err(|e| self.internal(context, e))
    }

    /// The records with their statuses checked now.
    async fn show(&self, env: AgentEnv, records: Vec<Record>) -> Result<Vec<Agent>, Response> {
        let kinds = self.kinds.clone();
        self.off_db("check agents", move || {
            registry::show(records, &env, &kinds)
        })
        .await
    }

    /// The record with its status checked now.
    pub async fn show_one(&self, env: AgentEnv, record: Record) -> Result<Agent, Response> {
        let kinds = self.kinds.clone();
        self.off_db("check agents", move || {
            registry::show_one(record, &env, &kinds)
        })
        .await
    }
}

#[cfg(test)]
mod tests;

fn either(result: Result<Response, Response>) -> Response {
    result.unwrap_or_else(|resp| resp)
}

/// `GET /api/agent-kinds`.
async fn kinds(State(state): State<AgentsState>) -> Response {
    let kinds: Vec<Value> = state
        .kinds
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

/// The agent New conversation picks first, if it is still registered.
fn default_agent(
    c: &rusqlite::Connection,
    records: &[Record],
) -> Result<Option<String>, AgentError> {
    let id: Option<String> = c
        .query_row("SELECT agent_id FROM default_agent WHERE id = 1", [], |r| {
            r.get(0)
        })
        .map(Some)
        .or_else(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => Ok(None),
            e => Err(e),
        })
        .map_err(|e| AgentError::Db(e.to_string()))?;
    Ok(id.filter(|id| records.iter().any(|r| &r.id == id)))
}

/// `GET /api/agents`: `{"agents": [...], "defaultAgentId": "..." | null}`.
async fn list(State(state): State<AgentsState>) -> Response {
    either(
        async {
            let env = state.agent_env()?;
            let (records, default_id) = state
                .with_db("list agents", |c| {
                    let records = registry::records(c)?;
                    let default_id = default_agent(c, &records)?;
                    Ok((records, default_id))
                })
                .await?;
            let agents = state.show(env, records).await?;
            Ok(Json(json!({ "agents": agents, "defaultAgentId": default_id })).into_response())
        }
        .await,
    )
}

/// `PUT /api/agents/default` with `{"id": "..."}` (that agent becomes the default) or
/// `{"id": null}` (no default). An unknown id is a 404 like the other agent routes.
async fn set_default(
    State(state): State<AgentsState>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let id = match object(body).and_then(|b| match b.get("id") {
        Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        _ => Err(ApiError::bad_request("\"id\" must be a string or null.")),
    }) {
        Ok(id) => id,
        Err(e) => return e.into_response(),
    };
    either(
        async {
            let saved = id.clone();
            state
                .with_db("set the default agent", move |c| {
                    match &saved {
                        Some(id) => {
                            registry::record(c, id)?;
                            c.execute(
                                "INSERT INTO default_agent (id, agent_id) VALUES (1, ?1)
                                 ON CONFLICT (id) DO UPDATE SET agent_id = excluded.agent_id",
                                [id],
                            )
                            .map_err(|e| AgentError::Db(e.to_string()))?;
                        }
                        None => {
                            c.execute("DELETE FROM default_agent", [])
                                .map_err(|e| AgentError::Db(e.to_string()))?;
                        }
                    }
                    Ok(())
                })
                .await?;
            Ok(Json(json!({ "defaultAgentId": id })).into_response())
        }
        .await,
    )
}

/// `GET /api/agents/scan`: runs each CLI's `--version` (in parallel, 5 s each at most).
async fn scan(State(state): State<AgentsState>) -> Response {
    either(
        async {
            let env = state.agent_env()?;
            let kinds = state.kinds.clone();
            let found = state
                .off_db("scan", move || {
                    hub_agent_base::scan(&env, hub_platform::VERSION_TIMEOUT, &kinds)
                })
                .await?;
            Ok(Json(found).into_response())
        }
        .await,
    )
}

/// `POST /api/agents` with `{"kind": "...", "dir": null | "...", "name": "..."}`.
async fn add(State(state): State<AgentsState>, body: Result<Bytes, BytesRejection>) -> Response {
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
            let (check_env, kinds) = (env.clone(), state.kinds.clone());
            let prepared = state
                .off_db("check new agent", move || {
                    registry::prepare(
                        &check_env,
                        NewAgent {
                            kind: &kind,
                            dir: dir.as_deref(),
                            name: &name,
                        },
                        &kinds,
                    )
                })
                .await?
                .map_err(|e| state.agent_error(e))?;
            let record = state
                .with_db("add agent", move |c| registry::insert(c, &prepared))
                .await?;
            state.changes.changed();
            let agent = state.show_one(env, record).await?;
            Ok((StatusCode::CREATED, Json(agent)).into_response())
        }
        .await,
    )
}

/// `PATCH /api/agents/{id}` with `{"name": "..."}`.
async fn rename(
    State(state): State<AgentsState>,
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

/// `DELETE /api/agents/{id}`: the agent and its sessions in the list; the agent's folder and
/// history are not touched. A sign-in of it that goes on ends.
async fn remove(State(state): State<AgentsState>, Path(id): Path<String>) -> Response {
    match state.changes.removing(&id).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => state.change_error("remove agent", e),
    }
}

/// `GET /api/agents/{id}/account`: the e-mail of the account the agent is signed in with, read
/// on each request (never cached or logged); `null` when there is none or it cannot be read.
async fn account(State(state): State<AgentsState>, Path(id): Path<String>) -> Response {
    either(
        async {
            let env = state.agent_env()?;
            let record = state
                .with_db("read agent", move |c| registry::record(c, &id))
                .await?;
            let email = match state.kinds.find(&record.kind) {
                None => None,
                Some(kind) => {
                    let ctx = AgentCtx {
                        env: &env,
                        dir: record.dir.as_deref().map(std::path::Path::new),
                    };
                    email_within(kind, ctx, ACCOUNT_TIMEOUT).await
                }
            };
            Ok(Json(json!({ "email": email })).into_response())
        }
        .await,
    )
}

/// The kind's e-mail, or `None` once `limit` has passed. A read already on a blocking thread
/// finishes on its own; only its answer is no longer waited for.
async fn email_within(kind: &dyn AgentKind, ctx: AgentCtx<'_>, limit: Duration) -> Option<String> {
    tokio::time::timeout(limit, kind.account_email(ctx))
        .await
        .ok()
        .flatten()
}
