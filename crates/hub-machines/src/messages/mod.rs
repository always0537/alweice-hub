mod inbox;
pub(crate) mod mail;
mod remote;
pub(crate) mod requests;
mod services;
mod tool;

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use hub_base::tool::ToolOutcome;
use serde::Serialize;
use serde_json::Value;
use ulid::Ulid;

use hub_base::auth::sha256_hex;
use hub_base::error::ApiError;
use hub_base::log::Log;
use hub_base::once::Once;
use hub_base::paths::MAX_TEXT;
pub use inbox::{Delivered, InboxError, Mail, MailFrom, Reachable, SessionInbox};
use requests::{Answer, Requests, Unanswered};
pub use tool::{ListSessions, SendMessage};

use crate::machines::cache::KnownSession;
use crate::machines::{MachineId, MachineView, Machines, Route};
use crate::relays::Relays;
use crate::service_tools::ServiceTools;

pub(crate) type Received = Once<Ulid, Delivered>;

pub(crate) const MAIL_WAIT: Duration = Duration::from_secs(60);

const LIST_SESSIONS: &str = "list_sessions";
const SEND_MESSAGE: &str = "send_message";

const DELIVERED: &str = "Delivered to the session.";
const MACHINE_OFFLINE: &str = "the session's machine is offline.";
const UNKNOWN: &str =
    "It is not known whether the message was delivered. Do not send it again without checking.";
const OWNER_AWAY: &str = "The Hub that started this session is not connected.";
const NO_ANSWER: &str = "The Hub that started this session did not answer.";
const SEND_OWNER_AWAY: &str = "Not delivered: the Hub that started this session is not connected.";

pub struct Messages {
    machine: String,
    log: Log,
    mail_wait: Duration,
    requests: Requests,
    handled: Once<(MachineId, Ulid), Option<Answer>>,
    services: Arc<ServiceTools>,
    inbox: OnceLock<Arc<dyn SessionInbox>>,
    machines: OnceLock<Machines>,
}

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
    pub(crate) fn new(
        machine: String,
        log: Log,
        relays: Relays,
        services: Arc<ServiceTools>,
        mail_wait: Duration,
        request_wait: Duration,
    ) -> Messages {
        Messages {
            machine,
            log,
            mail_wait,
            requests: Requests::new(relays, request_wait),
            handled: Once::default(),
            services,
            inbox: OnceLock::new(),
            machines: OnceLock::new(),
        }
    }

    pub(crate) fn set_inbox(&self, inbox: Arc<dyn SessionInbox>) {
        let _ = self.inbox.set(inbox);
    }

    pub(crate) fn set_machines(&self, machines: Machines) {
        let _ = self.machines.set(machines);
    }

    fn inbox(&self) -> Result<&Arc<dyn SessionInbox>, InboxError> {
        self.inbox.get().ok_or(InboxError::ShuttingDown)
    }

    pub(crate) fn requests(&self) -> &Requests {
        &self.requests
    }

    async fn call(&self, by: &str, tool: &'static str, args: Value) -> ToolOutcome {
        let Some(asked) = self.ask_owner(by, tool, args.clone()).await else {
            return self.handle(by, tool, &args).await;
        };
        let why = match asked {
            Ok(Answer::Done(outcome)) => return outcome,
            Ok(Answer::Ask | Answer::Go) => Unanswered::Taken,
            Err(why) => why,
        };
        let text = match (tool, why) {
            (SEND_MESSAGE, Unanswered::Taken) => UNKNOWN,
            (SEND_MESSAGE, _) => SEND_OWNER_AWAY,
            (_, Unanswered::NoRelay) => OWNER_AWAY,
            _ => NO_ANSWER,
        };
        ToolOutcome::Err(text.to_string())
    }

    async fn ask_owner(
        &self,
        by: &str,
        tool: &'static str,
        args: Value,
    ) -> Option<Result<Answer, Unanswered>> {
        let owner = self.inbox().ok()?.owner_elsewhere(by).await?;
        Some(self.requests.ask(owner, by, tool, args).await)
    }

    async fn handle(&self, by: &str, tool: &str, args: &Value) -> ToolOutcome {
        match tool {
            LIST_SESSIONS => self.list(by).await,
            SEND_MESSAGE => self.send(by, args).await,
            _ => ToolOutcome::Err(format!("Unknown tool: {tool}")),
        }
    }

    fn reason(&self, err: InboxError) -> String {
        match err {
            InboxError::Internal(detail) => {
                self.log.error(&format!("messages: {detail}"));
                ApiError::internal().message
            }
            other => other.to_string(),
        }
    }

    async fn listed(&self, by: &str) -> Result<Vec<Listed>, InboxError> {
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
        let sessions = self.inbox()?.reachable().await?;
        let mut all: Vec<Listed> = sessions.into_iter().map(listed).collect();
        if let Some(machines) = self.machines.get() {
            for machine in machines.list() {
                all.extend(on_machine(machines, &machine, by).await);
            }
        }
        all.sort_by(|a, b| (b.updated_at, &b.id).cmp(&(a.updated_at, &a.id)));
        Ok(all)
    }

    async fn list(&self, by: &str) -> ToolOutcome {
        match self.listed(by).await {
            Ok(sessions) => {
                ToolOutcome::Ok(serde_json::to_string(&List { sessions }).unwrap_or_default())
            }
            Err(e) => ToolOutcome::Err(self.reason(e)),
        }
    }

    async fn send(&self, by: &str, args: &Value) -> ToolOutcome {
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

    async fn deliver(&self, by: &str, to: &str, text: &str) -> Result<ToolOutcome, InboxError> {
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
            .ok_or(InboxError::SessionNotFound)?;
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
            let (machines, services) = (machines.clone(), self.services.clone());
            let wait = self.mail_wait;
            return remote::hand_over(machines, services, machine, to, mail, wait).await;
        }
        self.inbox()?.deliver(to, mail).await?;
        Ok(ToolOutcome::Ok(DELIVERED.to_string()))
    }
}
