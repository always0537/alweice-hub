mod inbox;
pub(crate) mod mail;
mod owner_tools;
mod remote;
pub(crate) mod requests;
mod services;
mod sight;
mod tool;

use std::ops::Not;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use hub_live::tool::ToolOutcome;
use serde::Serialize;
use serde_json::Value;
use tokio::time::Instant;
use ulid::Ulid;

use hub_base::error::ApiError;
use hub_base::log::Log;
use hub_base::paths::MAX_TEXT;
use hub_live::once::Once;
pub use inbox::{Delivered, InboxError, Mail, MailFrom, SessionInbox};
pub use owner_tools::OwnerTools;
pub use remote::{Asker, Asking, Unasked};
pub use requests::REQUEST_WAIT;
use requests::{Answer, Requests, Unanswered};
pub use sight::{Handed, InSight, Reach, Reached, Sight};
pub use tool::{ListSessions, SendMessage};

use crate::machines::{MachineId, Machines};
use crate::relays::Relays;
use crate::service_tools::ServiceTools;

pub(crate) type Received = Once<Ulid, Delivered>;

pub(crate) const MAIL_WAIT: Duration = Duration::from_secs(60);
pub const REACH_WAIT: Duration = Duration::from_secs(50);
const SEND_MESSAGE_WAIT: Duration = REQUEST_WAIT.saturating_sub(Duration::from_secs(5));

const LIST_SESSIONS: &str = "list_sessions";
const SEND_MESSAGE: &str = "send_message";

const DELIVERED: &str = "Delivered to the session.";
const DELIVERED_IN_TEAM: &str = "Delivered. list_sessions shows \"unread\" until it has read it.";
const MACHINE_OFFLINE: &str = "the session's machine is offline.";
const STILL_CONNECTING: &str =
    "Alweice Hub is still connecting to the session's machine. Try again in a minute.";
const TEAM_RUN_ELSEWHERE: &str = "That session's team is run by another Hub.";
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
    owner_tools: OnceLock<Arc<dyn OwnerTools>>,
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
    #[serde(skip_serializing_if = "Not::not")]
    worker: bool,
    #[serde(skip_serializing_if = "Not::not")]
    lead: bool,
    #[serde(skip_serializing_if = "is_none")]
    unread: i64,
    #[serde(skip)]
    updated_at: i64,
    #[serde(skip)]
    on: Option<MachineId>,
    #[serde(skip)]
    is_run_elsewhere: bool,
}

fn is_none(count: &i64) -> bool {
    *count == 0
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

fn offline_machine_of<'a>(listed: &'a [Listed], session: &str) -> Option<&'a MachineId> {
    let there = listed.iter().find(|s| s.id == session);
    there.filter(|s| s.state == OFFLINE)?.on.as_ref()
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
            owner_tools: OnceLock::new(),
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

    pub(crate) fn set_owner_tools(&self, tools: Arc<dyn OwnerTools>) {
        let _ = self.owner_tools.set(tools);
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
                if let Ok(sight) = self.sight()
                    && let Some(done) = sight.call(by, tool, args).await
                {
                    return done;
                }
                if let Some(tools) = self.owner_tools.get()
                    && let Some(done) = tools.call(by, tool, args).await
                {
                    return done;
                }
                ToolOutcome::Err(format!("Unknown tool: {tool}"))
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
                worker: s.is_worker,
                lead: s.is_lead,
                unread: s.unread,
                updated_at: s.updated_at,
                on: s.on,
                is_run_elsewhere: s.is_run_elsewhere,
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
        let until = Instant::now() + SEND_MESSAGE_WAIT;
        let sending_wait = || self.mail_wait.min(until - Instant::now());
        let sight = self.sight()?;
        let mut listed = self.listed(by).await?;
        if let Some(machine) = offline_machine_of(&listed, to) {
            match sight.reach(machine, REACH_WAIT).await {
                Reached::Up => listed = self.listed(by).await?,
                Reached::Offline => return Ok(not_delivered(MACHINE_OFFLINE)),
                Reached::StillTrying => return Ok(not_delivered(STILL_CONNECTING)),
            }
        }
        let Some(there) = listed.iter().find(|s| s.id == to) else {
            return Ok(not_delivered("no such session in list_sessions."));
        };
        if there.state == OFFLINE {
            return Ok(not_delivered(MACHINE_OFFLINE));
        }
        if there.state == ENDED && there.is_run_elsewhere {
            return Ok(not_delivered(TEAM_RUN_ELSEWHERE));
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
        if let Some(handed) = sight.send(to, &mail, sending_wait()).await {
            return Ok(match handed {
                Handed::Delivered => ToolOutcome::Ok(DELIVERED_IN_TEAM.to_string()),
                Handed::Refused(why) => not_delivered(&why),
                Handed::Offline => not_delivered(MACHINE_OFFLINE),
                Handed::Unknown => ToolOutcome::Err(UNKNOWN.to_string()),
            });
        }
        if let (Some(machine), Some(machines)) = (on, self.machines.get()) {
            let asker = Asker::new(machines.clone(), self.services.clone());
            return remote::hand_over(asker, machine, to, mail, sending_wait()).await;
        }
        self.inbox()?.deliver(to, mail).await?;
        Ok(ToolOutcome::Ok(DELIVERED.to_string()))
    }
}

#[cfg(test)]
pub(crate) mod tests;
