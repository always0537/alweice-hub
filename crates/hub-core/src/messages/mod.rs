//! Messages between sessions (PRD-57 I4): what the tools `list_sessions` and `send_message` do.
//!
//! [`Messages`] acts for a session as the Hub that owns it, whoever passed the call on: the tools
//! ([`tool`]) only find out whether this Hub is that one.

mod received;
mod tool;

use std::sync::{Arc, OnceLock, Weak};

use hub_agent::session::{Mail, MailFrom};
use serde::Serialize;
use serde_json::Value;

pub(crate) use received::Received;
pub(crate) use tool::{ListSessions, SendMessage};

use crate::agent_mcp::ToolOutcome;
use crate::error::ApiError;
use crate::log::Log;
use crate::sessions::{Caller, Reachable, SessionError, Sessions};

/// The longest text of a message, in bytes.
pub(crate) const MAX_TEXT: usize = 64 * 1024;

const OWNER_AWAY: &str = "The Hub that started this session is not connected.";
const SEND_OWNER_AWAY: &str = "Not delivered: the Hub that started this session is not connected.";

pub(crate) struct Messages {
    /// What this computer is called.
    machine: String,
    log: Log,
    /// Set once, after the tools were made: the sessions hold the endpoint that holds the tools,
    /// so this must not keep them alive.
    sessions: OnceLock<Weak<Sessions>>,
}

/// One entry of `list_sessions`, its keys in the order the agent reads them.
#[derive(Debug, Serialize)]
struct Listed {
    id: String,
    title: String,
    agent: String,
    machine: String,
    folder: String,
    state: &'static str,
    you: bool,
}

#[derive(Serialize)]
struct List {
    sessions: Vec<Listed>,
}

fn not_delivered(why: &str) -> ToolOutcome {
    ToolOutcome::Err(format!("Not delivered: {why}"))
}

impl Messages {
    pub(crate) fn new(machine: String, log: Log) -> Messages {
        Messages {
            machine,
            log,
            sessions: OnceLock::new(),
        }
    }

    pub(crate) fn set_sessions(&self, sessions: &Arc<Sessions>) {
        let _ = self.sessions.set(Arc::downgrade(sessions));
    }

    fn sessions(&self) -> Result<Arc<Sessions>, SessionError> {
        self.sessions
            .get()
            .and_then(Weak::upgrade)
            .ok_or(SessionError::ShuttingDown)
    }

    /// Whether session `id`, which runs here, is this Hub's own.
    async fn owns(&self, id: &str) -> bool {
        match self.sessions() {
            Ok(sessions) => sessions.may_talk(id, &Caller::Here).await.is_ok(),
            Err(_) => false,
        }
    }

    /// Why something failed, as the agent may read it.
    fn reason(&self, err: SessionError) -> String {
        match err {
            SessionError::Internal(detail) => {
                self.log.error(&format!("messages: {detail}"));
                ApiError::internal().message
            }
            other => other.to_string(),
        }
    }

    async fn listed(&self, by: &str) -> Result<Vec<Listed>, SessionError> {
        let listed = |s: Reachable| Listed {
            you: s.id == by,
            id: s.id,
            title: s.title,
            agent: s.agent_name,
            machine: self.machine.clone(),
            folder: s.cwd,
            state: if s.running { "running" } else { "ended" },
        };
        let sessions = self.sessions()?.reachable().await?;
        Ok(sessions.into_iter().map(listed).collect())
    }

    /// `list_sessions` called by session `by`.
    pub(crate) async fn list(&self, by: &str) -> ToolOutcome {
        match self.listed(by).await {
            Ok(sessions) => {
                // Strings and booleans always serialize.
                ToolOutcome::Ok(serde_json::to_string(&List { sessions }).unwrap_or_default())
            }
            Err(e) => ToolOutcome::Err(self.reason(e)),
        }
    }

    /// `send_message` called by session `by` with `args`.
    pub(crate) async fn send(&self, by: &str, args: &Value) -> ToolOutcome {
        let field = |key: &str| args.get(key).and_then(Value::as_str);
        let (Some(to), Some(text)) = (field("session"), field("text")) else {
            return not_delivered("\"session\" and \"text\" must be strings.");
        };
        if text.len() > MAX_TEXT {
            return not_delivered("the message is too long (64 KB at most).");
        }
        if text.trim().is_empty() {
            return not_delivered("the message is empty.");
        }
        if to == by {
            return not_delivered("that is this session.");
        }
        match self.deliver(by, to, text).await {
            Ok(outcome) => outcome,
            Err(e) => not_delivered(&self.reason(e)),
        }
    }

    async fn deliver(&self, by: &str, to: &str, text: &str) -> Result<ToolOutcome, SessionError> {
        let listed = self.listed(by).await?;
        if !listed.iter().any(|s| s.id == to) {
            return Ok(not_delivered("no such session in list_sessions."));
        }
        let from = listed
            .into_iter()
            .find(|s| s.you)
            .ok_or(SessionError::SessionNotFound)?;
        let mail = Mail {
            from: MailFrom {
                session: from.id,
                title: from.title,
                agent: from.agent,
                machine: from.machine,
            },
            text: text.to_string(),
        };
        self.sessions()?.deliver(to, mail).await?;
        Ok(ToolOutcome::Ok("Delivered to the session.".to_string()))
    }
}
