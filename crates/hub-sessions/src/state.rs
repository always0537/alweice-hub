use std::sync::Arc;

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use hub_agent_base::registry::{self, Agent, Record};
use hub_agent_base::{AgentEnv, AgentError, ErrorClass, Kinds};
use hub_base::clock::Clock;
use hub_base::error::{self, ApiError};
use hub_base::log::Log;
use hub_base::{AuthState, CoreConfig, Db};
use hub_files::FilesState;
use hub_live::tool::ToolSource;

use crate::agent_mcp::AgentMcp;
use crate::sessions::{SessionError, Sessions};
use crate::sessions_api;
use crate::sign_ins::SignIns;
use crate::variables::Keeper;

#[derive(Clone)]
pub struct SessionsState {
    pub sessions: Arc<Sessions>,
    pub agent_mcp: Arc<AgentMcp>,
    pub sign_ins: SignIns,
    pub(crate) variables: Arc<Keeper>,
    pub log: Log,
    pub config: CoreConfig,
    pub db: Db,
    pub clock: Arc<dyn Clock>,
    pub auth: AuthState,
    pub files: FilesState,
    pub kinds: Kinds,
    pub agent_env: Option<AgentEnv>,
}

impl SessionsState {
    pub fn set_tool_source(&self, source: Arc<dyn ToolSource>) {
        self.agent_mcp.set_source(source);
    }

    /// Logged: `context` and `err` must not hold secrets.
    pub(crate) fn internal(&self, context: &str, err: impl std::fmt::Display) -> ApiError {
        error::internal(&self.log, context, err)
    }

    pub fn session_error(&self, context: &str, err: SessionError) -> Response {
        sessions_api::session_error(&self.log, context, err)
    }

    pub(crate) fn agent_env(&self) -> Result<AgentEnv, Response> {
        self.agent_env.clone().ok_or_else(|| {
            self.internal("agents", hub_platform::NO_HOME_MESSAGE)
                .into_response()
        })
    }

    pub(crate) async fn with_db<T, F>(&self, context: &str, f: F) -> Result<T, Response>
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

    pub(crate) async fn show_one(&self, env: AgentEnv, record: Record) -> Result<Agent, Response> {
        let kinds = self.kinds.clone();
        tokio::task::spawn_blocking(move || registry::show_one(record, &env, &kinds))
            .await
            .map_err(|e| self.internal("check agents", e).into_response())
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
}
