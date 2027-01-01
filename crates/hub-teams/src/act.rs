use std::collections::BTreeMap;
use std::fmt;

use async_trait::async_trait;
use hub_agent_base::session::{AnsweredBy, Mail, MailFrom, RequestOutcome};
use hub_base::body;
use serde::{Deserialize, Serialize, Serializer};
use serde_json::{Value, json};
use ulid::Ulid;

use crate::session::{HandedBy, Member, Session, Team};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActError {
    Offline { machine: String },
    Refused { code: String, message: String },
    Unknown,
}

impl ActError {
    pub fn refused(code: impl Into<String>, message: impl Into<String>) -> ActError {
        ActError::Refused {
            code: code.into(),
            message: message.into(),
        }
    }
}

impl fmt::Display for ActError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ActError::Offline { machine } => write!(f, "{machine} is offline."),
            ActError::Refused { message, .. } => f.write_str(message),
            ActError::Unknown => f.write_str("The machine did not answer."),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Listing {
    pub sessions: Vec<Session>,
    pub seq: u64,
    pub run: String,
}

impl Listing {
    pub fn read(list: &Value) -> Option<Listing> {
        Some(Listing {
            sessions: list["sessions"]
                .as_array()?
                .iter()
                .filter_map(Session::read)
                .collect(),
            seq: list["seq"].as_u64().unwrap_or_default(),
            run: list["run"].as_str().unwrap_or_default().to_string(),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct Pause {
    pub until: i64,
    pub spending: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentQuota {
    pub agent_id: String,
    pub paused: Option<Pause>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Quotas {
    pub agents: Vec<AgentQuota>,
    pub seq: u64,
}

impl Quotas {
    pub fn read(list: &Value) -> Option<Quotas> {
        let agents = list["quotas"].as_array()?.iter();
        Some(Quotas {
            agents: agents
                .filter_map(|quota| AgentQuota::deserialize(quota).ok())
                .collect(),
            seq: list["seq"].as_u64().unwrap_or_default(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Agent {
    pub id: String,
    pub name: String,
    pub kind_name: String,
    pub status: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Agents {
    pub agents: Vec<Agent>,
    pub default_agent_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LeadOfWorker {
    #[serde(flatten)]
    pub member: Member,
    pub agent: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Task {
    pub from: MailFrom,
    pub text: String,
}

fn as_text<S: Serializer>(id: &Ulid, to: S) -> Result<S::Ok, S::Error> {
    to.collect_str(id)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NewWorker {
    #[serde(serialize_with = "as_text")]
    pub id: Ulid,
    pub agent_id: String,
    pub cwd: String,
    pub lead: LeadOfWorker,
    pub task: Task,
    pub title: Option<String>,
    pub model: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RunSchedule {
    pub id: String,
    pub name: String,
    pub machine: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum RunTo {
    #[serde(rename = "session")]
    Session(String),
    #[serde(untagged, rename_all = "camelCase")]
    New {
        agent_id: String,
        cwd: String,
        model: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NewRun {
    #[serde(serialize_with = "as_text")]
    pub id: Ulid,
    pub schedule: RunSchedule,
    pub text: String,
    pub to: RunTo,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    Working,
    Done,
    Failed,
    Stopped,
    CutOff,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RunStatus {
    pub id: String,
    pub session: String,
    pub state: RunState,
    pub why: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub no: i64,
    pub read: i64,
    pub state: Option<String>,
    pub reason: Option<String>,
    pub background: u32,
    pub reply: Option<String>,
    pub user_said: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TeamMail {
    pub id: String,
    pub mail: Mail,
    pub wake: bool,
    pub start: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MailEnd {
    Done,
    Stopped,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeptWhy {
    Ended,
    Quota,
    Stopped,
    Later,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum MailState {
    Waiting,
    Read,
    Over { end: MailEnd },
    Dropped,
    Kept { why: KeptWhy },
}

impl MailState {
    pub(crate) fn is_last(self) -> bool {
        !matches!(self, MailState::Waiting | MailState::Read)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct MailStatus {
    pub id: String,
    #[serde(flatten)]
    pub state: MailState,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RequestClosed {
    pub request_id: String,
    pub outcome: RequestOutcome,
    pub label: Option<String>,
    pub by: Option<AnsweredBy>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum LeadAnswer {
    Allow,
    Answers(BTreeMap<String, Vec<String>>),
    Refuse { reason: String, from: MailFrom },
}

#[async_trait]
pub trait TeamSessions: Send + Sync {
    async fn list(&self) -> Result<Listing, ActError>;

    async fn quotas(&self) -> Result<Quotas, ActError>;

    async fn agents(&self) -> Result<Agents, ActError>;

    async fn create(&self, worker: NewWorker) -> Result<Session, ActError>;

    async fn set_lead(&self, session: &str, lead: Option<Member>) -> Result<Session, ActError>;

    async fn set_team(
        &self,
        session: &str,
        team: Option<Team>,
        was: Option<String>,
    ) -> Result<Session, ActError>;

    async fn report(&self, session: &str) -> Result<Report, ActError>;

    async fn read(&self, session: &str, no: i64) -> Result<(), ActError>;

    async fn mail(&self, session: &str, mail: TeamMail) -> Result<MailStatus, ActError>;

    async fn stop(&self, session: &str) -> Result<(), ActError>;

    async fn end(&self, session: &str) -> Result<(), ActError>;

    async fn ask_user(
        &self,
        session: &str,
        request: &str,
        by: HandedBy,
        note: Option<String>,
    ) -> Result<(), ActError>;

    async fn answer(
        &self,
        session: &str,
        request: &str,
        answer: LeadAnswer,
    ) -> Result<(), ActError>;

    async fn take_over(&self, session: &str) -> Result<Session, ActError>;

    async fn resume(&self, session: &str) -> Result<Session, ActError>;

    async fn remove(&self, session: &str) -> Result<(), ActError>;

    async fn remove_agent(&self, agent: &str) -> Result<(), ActError>;

    async fn start_run(&self, run: NewRun) -> Result<RunStatus, ActError>;

    async fn run(&self, id: Ulid) -> Result<RunStatus, ActError>;

    async fn forget_run(&self, id: Ulid) -> Result<(), ActError>;
}

pub(crate) fn check_texts(sent: &impl Serialize) -> Result<(), ActError> {
    let checked = body::check_texts([&json!(sent)]);
    checked.map_err(|e| ActError::refused(e.code, e.message))
}

#[cfg(test)]
mod tests;
