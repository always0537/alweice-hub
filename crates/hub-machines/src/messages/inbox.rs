use std::fmt;

use async_trait::async_trait;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use hub_base::caller::{Caller, Launch};
use serde::{Deserialize, Serialize};

use hub_base::error::{ApiError, internal};
use hub_base::log::Log;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MailFrom {
    pub session: String,
    pub title: String,
    pub agent: String,
    pub machine: String,
}

#[derive(Debug, Clone)]
pub struct Mail {
    pub from: MailFrom,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct Reachable {
    pub id: String,
    pub title: String,
    pub agent_name: String,
    pub cwd: String,
    pub updated_at: i64,
    pub running: bool,
}

pub type Delivered = (Result<(), InboxError>, Option<Launch>);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InboxError {
    SessionNotFound,
    SessionEnded,
    StartedElsewhere,
    ShuttingDown,
    Refused {
        status: StatusCode,
        code: &'static str,
        message: String,
    },
    Internal(String),
}

impl InboxError {
    fn code(&self) -> &'static str {
        match self {
            InboxError::SessionNotFound => "SESSION_NOT_FOUND",
            InboxError::SessionEnded => "SESSION_ENDED",
            InboxError::StartedElsewhere => "STARTED_ELSEWHERE",
            InboxError::ShuttingDown => "SHUTTING_DOWN",
            InboxError::Refused { code, .. } => code,
            InboxError::Internal(_) => "INTERNAL",
        }
    }

    fn status(&self) -> StatusCode {
        match self {
            InboxError::SessionNotFound => StatusCode::NOT_FOUND,
            InboxError::SessionEnded | InboxError::StartedElsewhere => StatusCode::CONFLICT,
            InboxError::ShuttingDown => StatusCode::SERVICE_UNAVAILABLE,
            InboxError::Refused { status, .. } => *status,
            InboxError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    pub(crate) fn into_response(self, log: &Log, context: &str) -> Response {
        match self {
            InboxError::Internal(detail) => internal(log, context, detail).into_response(),
            other => ApiError::new(other.status(), other.code(), other.to_string()).into_response(),
        }
    }
}

impl fmt::Display for InboxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            InboxError::SessionNotFound => "Session not found.",
            InboxError::SessionEnded => "This session has ended.",
            InboxError::StartedElsewhere => "This session was started by another Hub.",
            InboxError::ShuttingDown => "Alweice Hub is shutting down.",
            InboxError::Refused { message, .. } => message,
            InboxError::Internal(detail) => detail,
        })
    }
}

#[async_trait]
pub trait SessionInbox: Send + Sync {
    async fn owner_elsewhere(&self, id: &str) -> Option<String>;

    async fn reachable(&self) -> Result<Vec<Reachable>, InboxError>;

    async fn deliver(&self, id: &str, mail: Mail) -> Result<(), InboxError>;

    async fn deliver_as(&self, id: &str, mail: Mail, caller: Caller) -> Delivered;

    fn is_owner(&self, id: &str, caller: &Caller) -> bool;
}
