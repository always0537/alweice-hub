//! Messages between sessions (PRD-57 I4): what the tools `list_sessions` and `send_message` do,
//! for the sessions of this machine and of the machines registered here.
//!
//! [`Messages`] acts for a session as the Hub that owns it, whoever passed the call on: the tools
//! ([`tool`]) only find out whether this Hub is that one.

mod received;
mod remote;
mod tool;

use std::collections::HashMap;
use std::sync::{Arc, OnceLock, Weak};
use std::time::Duration;

use hub_agent::session::{Mail, MailFrom};
use serde::Serialize;
use serde_json::Value;

pub(crate) use received::Received;
pub(crate) use tool::{ListSessions, SendMessage};

use crate::agent_mcp::ToolOutcome;
use crate::auth::sha256_hex;
use crate::error::ApiError;
use crate::log::Log;
use crate::machines::cache::KnownSession;
use crate::machines::{MachineId, MachineView, Machines, Route};
use crate::sessions::{Caller, Reachable, SessionError, Sessions};

/// The longest text of a message, in bytes.
pub(crate) const MAX_TEXT: usize = 64 * 1024;

/// How long the Hub a message is for may take: at worst it waits 10 seconds for the session to end
/// and 30 for it to start again.
pub(crate) const MAIL_WAIT: Duration = Duration::from_secs(60);

const DELIVERED: &str = "Delivered to the session.";
const MACHINE_OFFLINE: &str = "the session's machine is offline.";
const UNKNOWN: &str =
    "It is not known whether the message was delivered. Do not send it again without checking.";
const OWNER_AWAY: &str = "The Hub that started this session is not connected.";
const SEND_OWNER_AWAY: &str = "Not delivered: the Hub that started this session is not connected.";

pub(crate) struct Messages {
    /// What this computer is called.
    machine: String,
    log: Log,
    /// [`MAIL_WAIT`], or what a test set.
    mail_wait: Duration,
    /// Set once, after the tools were made: the sessions hold the endpoint that holds the tools,
    /// so this must not keep them alive.
    sessions: OnceLock<Weak<Sessions>>,
    /// Set once, as `sessions`: the machines are made after them.
    machines: OnceLock<Machines>,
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
    #[serde(skip)]
    updated_at: i64,
    /// The machine it is on; `None` for this one.
    #[serde(skip)]
    on: Option<MachineId>,
}

const RUNNING: &str = "running";
const ENDED: &str = "ended";
const OFFLINE: &str = "offline";

#[derive(Serialize)]
struct List {
    sessions: Vec<Listed>,
}

fn not_delivered(why: &str) -> ToolOutcome {
    ToolOutcome::Err(format!("Not delivered: {why}"))
}

/// The sessions on `machine`, as its list was last read: those of this Hub's own that run, and the
/// ended ones.
async fn on_machine(machines: &Machines, machine: &MachineView, by: &str) -> Vec<Listed> {
    let launches = machines.launches().of_machine(&machine.id).await;
    let own: HashMap<String, String> = launches
        .into_iter()
        .map(|(session, launch)| (session, sha256_hex(&launch)))
        .collect();
    let up = matches!(machines.route(&machine.id), Route::Up { .. });
    let listed = |s: KnownSession| {
        let state = match &s.owner {
            Some(owner) if own.get(&s.id) != Some(owner) => return None,
            _ if !up => OFFLINE,
            Some(_) => RUNNING,
            None => ENDED,
        };
        Some(Listed {
            you: s.id == by,
            id: s.id,
            title: s.title,
            agent: s.agent_name,
            machine: machine.name.clone(),
            folder: s.cwd,
            state,
            updated_at: s.updated_at,
            on: Some(machine.id.clone()),
        })
    };
    let known = machines.known_sessions(&machine.id).await;
    known.into_iter().filter_map(listed).collect()
}

impl Messages {
    pub(crate) fn new(machine: String, log: Log, mail_wait: Duration) -> Messages {
        Messages {
            machine,
            log,
            mail_wait,
            sessions: OnceLock::new(),
            machines: OnceLock::new(),
        }
    }

    pub(crate) fn set_sessions(&self, sessions: &Arc<Sessions>) {
        let _ = self.sessions.set(Arc::downgrade(sessions));
    }

    pub(crate) fn set_machines(&self, machines: Machines) {
        let _ = self.machines.set(machines);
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
            state: if s.running { RUNNING } else { ENDED },
            updated_at: s.updated_at,
            on: None,
        };
        let sessions = self.sessions()?.reachable().await?;
        let mut all: Vec<Listed> = sessions.into_iter().map(listed).collect();
        if let Some(machines) = self.machines.get() {
            for machine in machines.list() {
                all.extend(on_machine(machines, &machine, by).await);
            }
        }
        // As each machine's own list: newest change first, then the newest id.
        all.sort_by(|a, b| (b.updated_at, &b.id).cmp(&(a.updated_at, &a.id)));
        Ok(all)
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
        let Some(there) = listed.iter().find(|s| s.id == to) else {
            return Ok(not_delivered("no such session in list_sessions."));
        };
        if there.state == OFFLINE {
            return Ok(not_delivered(MACHINE_OFFLINE));
        }
        let on = there.on.clone();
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
        if let (Some(machine), Some(machines)) = (on, self.machines.get()) {
            return remote::hand_over(machines.clone(), machine, to, mail, self.mail_wait).await;
        }
        self.sessions()?.deliver(to, mail).await?;
        Ok(ToolOutcome::Ok(DELIVERED.to_string()))
    }
}
