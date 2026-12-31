mod inbox;
pub(crate) mod mail;
mod remote;
pub(crate) mod requests;
mod services;
mod sight;
mod tool;

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use hub_live::tool::ToolOutcome;
use serde::Serialize;
use serde_json::Value;
use ulid::Ulid;

use hub_base::error::ApiError;
use hub_base::log::Log;
use hub_base::paths::MAX_TEXT;
use hub_live::once::Once;
pub use inbox::{Delivered, InboxError, Mail, MailFrom, SessionInbox};
pub use remote::{Asker, Asking, Unasked};
pub use requests::REQUEST_WAIT;
use requests::{Answer, Requests, Unanswered};
pub use sight::{InSight, Reach, Sight};
pub use tool::{ListSessions, SendMessage};

use crate::machines::{MachineId, Machines};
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
pub const NO_ANSWER: &str = "The Hub that started this session did not answer.";
const SEND_OWNER_AWAY: &str = "Not delivered: the Hub that started this session is not connected.";

pub struct Messages {
    log: Log,
    mail_wait: Duration,
    requests: Requests,
    handled: Once<(MachineId, Ulid), Option<Answer>>,
    services: Arc<ServiceTools>,
    inbox: OnceLock<Arc<dyn SessionInbox>>,
    machines: OnceLock<Machines>,
    sight: OnceLock<Arc<dyn Sight>>,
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

impl Messages {
    pub(crate) fn new(
        log: Log,
        relays: Relays,
        services: Arc<ServiceTools>,
        mail_wait: Duration,
        request_wait: Duration,
    ) -> Messages {
        Messages {
            log,
            mail_wait,
            requests: Requests::new(relays, request_wait),
            handled: Once::default(),
            services,
            inbox: OnceLock::new(),
            machines: OnceLock::new(),
            sight: OnceLock::new(),
        }
    }

    pub(crate) fn set_inbox(&self, inbox: Arc<dyn SessionInbox>) {
        let _ = self.inbox.set(inbox);
    }

    pub(crate) fn set_machines(&self, machines: Machines) {
        let _ = self.machines.set(machines);
    }

    pub(crate) fn set_sight(&self, sight: Arc<dyn Sight>) {
        let _ = self.sight.set(sight);
    }

    fn sight(&self) -> Result<&Arc<dyn Sight>, InboxError> {
        self.sight.get().ok_or(InboxError::ShuttingDown)
    }

    fn inbox(&self) -> Result<&Arc<dyn SessionInbox>, InboxError> {
        self.inbox.get().ok_or(InboxError::ShuttingDown)
    }

    pub(crate) fn requests(&self) -> &Requests {
        &self.requests
    }

    pub async fn call(
        &self,
        by: &str,
        tool: &'static str,
        args: Value,
        if_unanswered: &str,
    ) -> ToolOutcome {
        let Some(asked) = self.ask_owner(by, tool, args.clone()).await else {
            return self.handle(by, tool, &args).await;
        };
        let why = match asked {
            Ok(Answer::Done(outcome)) => return outcome,
            Ok(Answer::Ask | Answer::Go) => Unanswered::Taken,
            Err(why) => why,
        };
        let text = match (tool, why) {
            (_, Unanswered::Taken) => if_unanswered,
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
            _ => {
                let done = match self.sight() {
                    Ok(sight) => sight.call(by, tool, args).await,
                    Err(_) => None,
                };
                done.unwrap_or_else(|| ToolOutcome::Err(format!("Unknown tool: {tool}")))
            }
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
        let seen = self.sight()?.seen_by(by).await?.into_iter();
        let mut all: Vec<Listed> = seen
            .map(|s| Listed {
                you: s.id == by,
                id: s.id,
                title: s.title,
                agent: s.agent_name,
                machine: s.machine_name,
                folder: s.cwd,
                state: match s.reach {
                    Reach::Running => RUNNING,
                    Reach::Ended => ENDED,
                    Reach::Offline => OFFLINE,
                },
                updated_at: s.updated_at,
                on: s.on,
            })
            .collect();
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
            let asker = Asker::new(machines.clone(), self.services.clone());
            return remote::hand_over(asker, machine, to, mail, self.mail_wait).await;
        }
        self.inbox()?.deliver(to, mail).await?;
        Ok(ToolOutcome::Ok(DELIVERED.to_string()))
    }
}

#[cfg(test)]
mod tests;
