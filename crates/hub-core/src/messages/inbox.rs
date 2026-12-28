//! What the messages need of the sessions of this machine ([`SessionInbox`]), which the core hands
//! in.

use std::fmt;

use async_trait::async_trait;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use hub_base::caller::{Caller, Launch};
use serde::{Deserialize, Serialize};

use crate::error::{ApiError, internal};
use crate::log::Log;

/// Who sent a mail. JSON, in this order:
/// `{"session":"01MB…","title":"Fix sign-in","agent":"Work","machine":"OFFICE-PC"}`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct MailFrom {
    /// The session's id in the Hub.
    pub session: String,
    pub title: String,
    /// The name the user gave the agent.
    pub agent: String,
    pub machine: String,
}

#[derive(Debug, Clone)]
pub(crate) struct Mail {
    pub from: MailFrom,
    /// As the sender wrote it.
    pub text: String,
}

/// A session of this machine that a session of this Hub's own can send a mail to.
#[derive(Debug, Clone)]
pub(crate) struct Reachable {
    pub id: String,
    pub title: String,
    pub agent_name: String,
    pub cwd: String,
    /// Unix seconds.
    pub updated_at: i64,
    pub running: bool,
}

/// What became of a mail, and the launch the caller got when an ended session was started for it,
/// also when the mail then did not reach the agent.
pub(crate) type Delivered = (Result<(), InboxError>, Option<Launch>);

/// Its text is what the user or the agent reads, but for [`InboxError::Internal`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum InboxError {
    SessionNotFound,
    SessionEnded,
    /// The session runs, and is not the caller's to talk to.
    StartedElsewhere,
    ShuttingDown,
    /// Any other refusal, as the sessions say it.
    Refused {
        status: StatusCode,
        code: &'static str,
        message: String,
    },
    /// Logged, never shown to the user.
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

    /// The answer to the request that failed; an internal error is logged under `context` and
    /// answered with the usual 500.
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
pub(crate) trait SessionInbox: Send + Sync {
    /// The SHA-256 of the launch of session `id`, once any start of it is over, when another Hub
    /// owns it.
    async fn owner_elsewhere(&self, id: &str) -> Option<String>;

    /// This Hub's own running sessions and every ended one.
    async fn reachable(&self) -> Result<Vec<Reachable>, InboxError>;

    /// Hands `mail` to the agent of session `id`, starting it first when it has ended: the
    /// session is this Hub's own then. `Ok` means the agent was given it, not that it read it.
    async fn deliver(&self, id: &str, mail: Mail) -> Result<(), InboxError>;

    /// [`SessionInbox::deliver`] for `caller`, whose the session must be when it runs, and is once
    /// it was started.
    async fn deliver_as(&self, id: &str, mail: Mail, caller: Caller) -> Delivered;

    /// Whether session `id` runs (or starts) and is `caller`'s.
    fn is_owner(&self, id: &str, caller: &Caller) -> bool;
}
