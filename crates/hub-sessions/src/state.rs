use std::sync::Arc;

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use hub_agent_base::registry::{self, Agent, Record};
use hub_agent_base::{AgentEnv, AgentError, ErrorClass, Kinds};
use hub_base::clock::Clock;
use hub_base::error::{self, ApiError};
use hub_base::log::Log;
use hub_base::tool::ToolSource;
use hub_base::{AuthState, CoreConfig, Db};
use hub_files::FilesState;

use crate::agent_mcp::AgentMcp;
use crate::sessions::{SessionError, Sessions};
use crate::sessions_api;
use crate::sign_ins::SignIns;
use crate::variables::Keeper;

/// What the routes of this part work with; its clones share everything.
#[derive(Clone)]
pub struct SessionsState {
    /// The session list.
    pub sessions: Arc<Sessions>,
    /// The agents' MCP endpoint: its tools and the key of each running launch.
    pub agent_mcp: Arc<AgentMcp>,
    /// The sign-ins to the agents' accounts (PRD-45).
    pub sign_ins: SignIns,
    /// What keeps the agents' variables in their settings files (PRD-68).
    pub(crate) variables: Arc<Keeper>,
    pub log: Log,
    pub config: CoreConfig,
    pub db: Db,
    pub clock: Arc<dyn Clock>,
    pub auth: AuthState,
    pub files: FilesState,
    pub kinds: Kinds,
    /// Where agents are looked at; `None` when the home folder is unknown.
    pub agent_env: Option<AgentEnv>,
}

impl SessionsState {
    /// Gives the agents the tools of `source` too. Call it once, before any session starts.
    pub fn set_tool_source(&self, source: Arc<dyn ToolSource>) {
        self.agent_mcp.set_source(source);
    }

    /// Logs what went wrong and returns the 500 to send. `context` and `err` must not hold
    /// secrets.
    pub(crate) fn internal(&self, context: &str, err: impl std::fmt::Display) -> ApiError {
        error::internal(&self.log, context, err)
    }

    /// [`sessions_api::session_error`] with this core's log.
    pub fn session_error(&self, context: &str, err: SessionError) -> Response {
        sessions_api::session_error(&self.log, context, err)
    }

    // The three below answer as those of hub-agents, which this crate may not depend on.

    /// Where agents are looked at; a 500 when the home folder is unknown.
    pub(crate) fn agent_env(&self) -> Result<AgentEnv, Response> {
        self.agent_env.clone().ok_or_else(|| {
            self.internal("agents", hub_platform::NO_HOME_MESSAGE)
                .into_response()
        })
    }

    /// Runs `f` on the database.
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

    /// The record with its status checked now.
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
