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

pub const MIGRATIONS: &[Migration] = &[Migration {
    number: 5,
    sql: include_str!("../migrations/0005_default_agent.sql"),
}];

pub fn rules() -> Vec<PathRule> {
    Vec::new()
}

pub type Hooks = ();

pub struct Deps {
    pub kinds: Kinds,
    pub agent_env: Option<AgentEnv>,
    pub changes: Arc<dyn AgentChanges>,
}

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
    /// `context` and `err` are logged: they must not hold secrets.
    fn internal(&self, context: &str, err: impl std::fmt::Display) -> Response {
        internal(&self.log, context, err).into_response()
    }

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

    async fn off_db<T, F>(&self, context: &str, f: F) -> Result<T, Response>
    where
        T: Send + 'static,
        F: FnOnce() -> T + Send + 'static,
    {
        tokio::task::spawn_blocking(f)
            .await
            .map_err(|e| self.internal(context, e))
    }

    async fn show(&self, env: AgentEnv, records: Vec<Record>) -> Result<Vec<Agent>, Response> {
        let kinds = self.kinds.clone();
        self.off_db("check agents", move || {
            registry::show(records, &env, &kinds)
        })
        .await
    }

    pub async fn listed(&self) -> Result<Value, Response> {
        let env = self.agent_env()?;
        let (records, default_id) = self
            .with_db("list agents", |c| {
                let records = registry::records(c)?;
                let default_id = default_agent(c, &records)?;
                Ok((records, default_id))
            })
            .await?;
        let agents = self.show(env, records).await?;
        Ok(json!({ "agents": agents, "defaultAgentId": default_id }))
    }

    pub async fn default_id(&self) -> Result<Option<String>, Response> {
        self.with_db("read the default agent", |c| {
            default_agent(c, &registry::records(c)?)
        })
        .await
    }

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

async fn list(State(state): State<AgentsState>) -> Response {
    either(state.listed().await.map(|list| Json(list).into_response()))
}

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
            state.changes.renamed(&record.id, &record.name);
            let agent = state.show_one(env, record).await?;
            Ok(Json(agent).into_response())
        }
        .await,
    )
}

async fn remove(State(state): State<AgentsState>, Path(id): Path<String>) -> Response {
    match state.changes.removing(&id).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => state.change_error("remove agent", e),
    }
}

/// The e-mail is never logged.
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

async fn email_within(kind: &dyn AgentKind, ctx: AgentCtx<'_>, limit: Duration) -> Option<String> {
    tokio::time::timeout(limit, kind.account_email(ctx))
        .await
        .ok()
        .flatten()
}
