//! The session list: which agent's session, in which working folder, with its title and last
//! change, kept in the `sessions` table. The conversation itself is never stored; it is read
//! from the agent's own history (through its adapter's `SessionDriver`) each time a session is
//! opened.

use std::fmt;
use std::time::Duration;

use axum::http::StatusCode;
use hub_agent::session::{DriverError, Item};
use serde::Serialize;

#[cfg(test)]
mod tests;

/// How long a driver call may take before it is given up (its future is dropped).
pub const DRIVER_TIMEOUT: Duration = Duration::from_secs(30);

/// The reason given when a driver call runs past [`DRIVER_TIMEOUT`].
pub const TIMEOUT_REASON: &str = "No reply within 30 seconds.";

/// A session in the list. JSON:
/// `{"id":"01JF9Q…","agentId":"01JF7K…","agentName":"claude code work","kindName":"Claude Code",
/// "agentSessionId":"8f1c2a4e-…","cwd":"D:\\work\\repo","title":"Refactor main.rs","updatedAt":1765180800}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionView {
    pub id: String,
    pub agent_id: String,
    /// The agent's current name.
    pub agent_name: String,
    /// What people call the agent's kind; the kind itself for a kind this version lacks.
    pub kind_name: String,
    pub agent_session_id: String,
    /// The normalized working folder.
    pub cwd: String,
    pub title: String,
    /// Unix seconds.
    pub updated_at: i64,
}

/// An opened session: its conversation, or `unavailable` when it cannot be read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ItemsView {
    pub items: Vec<Item>,
    pub unavailable: bool,
    pub session: SessionView,
}

/// A session the agent has in a folder, and whether it is already in the list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExistingView {
    pub agent_session_id: String,
    pub title: String,
    pub updated_at: Option<i64>,
    pub added: bool,
}

/// Why a session request failed. [`fmt::Display`] is the message shown to the user, and the
/// only place it is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionError {
    SessionNotFound,
    AgentNotFound,
    /// Removing an agent that does not exist: the agents routes' existing error.
    RemoveAgentNotFound,
    /// The agent's status is not OK; holds its hint.
    AgentUnavailable(String),
    AlreadyAdded,
    /// Holds the folder as it was asked for.
    CwdNotAbsolute(String),
    /// Holds the folder as it was asked for.
    CwdNotFound(String),
    BadSessionId,
    SessionNotInFolder,
    /// Holds only the reason ([`driver_reason`]).
    ListFailed(String),
    /// Logged, never shown to the user.
    Internal(String),
}

impl SessionError {
    pub fn code(&self) -> &'static str {
        match self {
            SessionError::SessionNotFound => "SESSION_NOT_FOUND",
            SessionError::AgentNotFound => "AGENT_NOT_FOUND",
            SessionError::RemoveAgentNotFound => "NOT_FOUND",
            SessionError::AgentUnavailable(_) => "AGENT_UNAVAILABLE",
            SessionError::AlreadyAdded => "ALREADY_ADDED",
            SessionError::CwdNotAbsolute(_) => "CWD_NOT_ABSOLUTE",
            SessionError::CwdNotFound(_) => "CWD_NOT_FOUND",
            SessionError::BadSessionId => "BAD_SESSION_ID",
            SessionError::SessionNotInFolder => "SESSION_NOT_IN_FOLDER",
            SessionError::ListFailed(_) => "LIST_FAILED",
            SessionError::Internal(_) => "INTERNAL",
        }
    }

    pub fn status(&self) -> StatusCode {
        match self {
            SessionError::SessionNotFound
            | SessionError::AgentNotFound
            | SessionError::RemoveAgentNotFound
            | SessionError::SessionNotInFolder => StatusCode::NOT_FOUND,
            SessionError::AgentUnavailable(_) | SessionError::AlreadyAdded => StatusCode::CONFLICT,
            SessionError::CwdNotAbsolute(_)
            | SessionError::CwdNotFound(_)
            | SessionError::BadSessionId => StatusCode::BAD_REQUEST,
            SessionError::ListFailed(_) => StatusCode::BAD_GATEWAY,
            SessionError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }
}

impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SessionError::SessionNotFound => f.write_str("Session not found."),
            SessionError::AgentNotFound | SessionError::RemoveAgentNotFound => {
                f.write_str("Agent not found.")
            }
            SessionError::AgentUnavailable(hint) => f.write_str(hint),
            SessionError::AlreadyAdded => f.write_str("This session is already in the list."),
            SessionError::CwdNotAbsolute(raw) if raw.is_empty() => {
                f.write_str("\"\" isn't an absolute path.")
            }
            SessionError::CwdNotAbsolute(raw) => write!(f, "{raw} isn't an absolute path."),
            SessionError::CwdNotFound(raw) => write!(f, "{raw} doesn't exist or isn't a folder."),
            SessionError::BadSessionId => f.write_str("Not a valid session id."),
            SessionError::SessionNotInFolder => f.write_str("This session isn't in that folder."),
            SessionError::ListFailed(reason) => f.write_str(reason),
            SessionError::Internal(detail) => f.write_str(detail),
        }
    }
}

impl std::error::Error for SessionError {}

/// Why a driver call failed, in words the user can act on. A timeout is [`TIMEOUT_REASON`].
pub(crate) fn driver_reason(err: &DriverError) -> String {
    match err {
        DriverError::CliNotFound => "The CLI wasn't found on PATH.".to_string(),
        DriverError::Spawn(why) => format!("Couldn't start the CLI: {why}"),
        DriverError::Protocol(why) => format!("Unexpected reply from the CLI: {why}"),
        DriverError::HistoryMissing => "This session's history is no longer available.".to_string(),
        DriverError::Rejected(_) | DriverError::Exited => err.to_string(),
    }
}
