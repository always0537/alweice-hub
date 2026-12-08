//! Sessions: what every adapter shares to read an agent's sessions. The types an adapter turns
//! its CLI's records into ([`SessionEvent`], [`Item`], [`Transcript`], [`ExistingSession`]), and
//! the check every session id passes before it is used in a path or sent to an agent
//! ([`valid_session_id`]).

use std::fmt;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::AgentEnv;

mod fold;
mod process;

pub use fold::{Folder, fold};
pub use process::{ExitInfo, StdioProcess};

#[cfg(any(test, feature = "fake"))]
pub mod script;

#[cfg(test)]
mod tests;

/// Something that happened in a session, as an adapter reports it. JSON:
/// `{"type":"text","data":{"messageId":"m3","delta":"..."}}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    content = "data",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum SessionEvent {
    /// A piece of the assistant's text; the pieces of one message are joined in order.
    Text { message_id: String, delta: String },
    /// A tool card appears. `title` is a verb and what it acts on (`Read src/main.rs`), made by
    /// the adapter.
    ToolCall { tool_call_id: String, title: String },
    /// The tool card's call succeeded or failed.
    ToolResult { tool_call_id: String, ok: bool },
}

/// One entry of a finished conversation, shown in order. JSON:
/// `{"type":"assistant","text":"...","messageId":"m3"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum Item {
    User {
        text: String,
    },
    Assistant {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message_id: Option<String>,
    },
    Tool {
        title: String,
        /// `None` when the call never got a result (the session was cut off); written as
        /// `null`, not left out.
        ok: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tool_call_id: Option<String>,
    },
}

/// Where an agent's CLI runs: the home folder and PATH, and the account's folder.
#[derive(Debug, Clone, Copy)]
pub struct AgentCtx<'a> {
    pub env: &'a AgentEnv,
    /// The account's folder; `None` for the kind's default folder.
    pub dir: Option<&'a Path>,
}

/// A finished session's content, with the title and last change its record holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transcript {
    pub items: Vec<Item>,
    /// `None` when the record has none.
    pub title: Option<String>,
    /// Unix seconds; `None` when the record has none.
    pub updated_at: Option<i64>,
}

/// A session the agent already has. JSON:
/// `{"agentSessionId":"8f1c...","title":"Refactor main.rs","updatedAt":1765180800}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExistingSession {
    /// The agent's own id for it.
    pub agent_session_id: String,
    /// Empty when the agent gives none.
    pub title: String,
    /// Unix seconds; `null` when unknown.
    pub updated_at: Option<i64>,
}

/// Why a session driver could not answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DriverError {
    /// The agent's CLI is not on PATH.
    CliNotFound,
    /// The CLI could not be started, or ended before it answered.
    Spawn(String),
    /// The CLI said something the adapter does not understand.
    Protocol(String),
    /// There is no record of the session.
    HistoryMissing,
    /// The agent refused, for example a mode that cannot be used.
    Rejected(String),
    /// The CLI has exited.
    Exited,
}

impl fmt::Display for DriverError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DriverError::CliNotFound => f.write_str("the agent's CLI was not found"),
            DriverError::Spawn(why) => write!(f, "cannot start the agent's CLI: {why}"),
            DriverError::Protocol(why) => write!(f, "unexpected answer from the agent: {why}"),
            DriverError::HistoryMissing => f.write_str("the session has no record"),
            DriverError::Rejected(why) => write!(f, "the agent refused: {why}"),
            DriverError::Exited => f.write_str("the agent's CLI has exited"),
        }
    }
}

impl std::error::Error for DriverError {}

/// Whether `id` is a UUID: 36 characters, `-` at the 9th, 14th, 19th and 24th, ASCII hex digits
/// (either case) everywhere else. Nothing is trimmed. An id that fails this must not be used in
/// a path or sent to an agent.
pub fn valid_session_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

/// How an adapter reads its agent's sessions. Each [`crate::AgentKind`] returns one.
///
/// Callers bound each call with a timeout and drop the future when it runs out, so a driver
/// keeps no timer of its own and must leave nothing running when dropped (a CLI it started is
/// killed with everything it started). A request from the agent that
/// the adapter does not know is answered with an error at once, never ignored; notifications
/// and fields it does not know are skipped.
#[async_trait::async_trait]
pub trait SessionDriver: Send + Sync {
    /// A finished session's content, with the title and last change its record holds.
    /// `Err(DriverError::HistoryMissing)` when there is no record of it.
    async fn history(
        &self,
        ctx: AgentCtx<'_>,
        agent_session_id: &str,
        cwd: &Path,
    ) -> Result<Transcript, DriverError>;

    /// The account's sessions in `cwd` (exactly that folder, once normalized), without
    /// sub-agents' or sub-conversations'. In no particular order.
    async fn list_existing(
        &self,
        ctx: AgentCtx<'_>,
        cwd: &Path,
    ) -> Result<Vec<ExistingSession>, DriverError>;
}

/// The error of an agent whose adapter cannot read sessions yet.
pub fn not_supported() -> DriverError {
    DriverError::Protocol("sessions are not supported for this agent yet".to_string())
}

/// The driver of an agent whose adapter cannot read sessions yet: every call is
/// [`not_supported`].
#[derive(Debug, Clone, Copy, Default)]
pub struct Unsupported;

/// The one [`Unsupported`] driver adapters return.
pub static UNSUPPORTED: Unsupported = Unsupported;

#[async_trait::async_trait]
impl SessionDriver for Unsupported {
    async fn history(
        &self,
        _ctx: AgentCtx<'_>,
        _agent_session_id: &str,
        _cwd: &Path,
    ) -> Result<Transcript, DriverError> {
        Err(not_supported())
    }

    async fn list_existing(
        &self,
        _ctx: AgentCtx<'_>,
        _cwd: &Path,
    ) -> Result<Vec<ExistingSession>, DriverError> {
        Err(not_supported())
    }
}
