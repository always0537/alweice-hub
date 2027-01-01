use std::cmp::Ordering;
use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use axum::http::StatusCode;
use hub_agent_base::registry::{self, Record};
use hub_agent_base::session::{
    AgentCtx, BackgroundItem, Choice, DriverError, ExistingSession, HubCommand, HubEvent, Item,
    MAX_PICTURES, Mail, Request, SessionDriver, UNSUPPORTED, valid_session_id,
};
use hub_agent_base::{AgentEnv, AgentError, Kinds, Status};
use rusqlite::Connection;
use serde::{Serialize, Serializer};
use tokio::task::JoinSet;

use crate::LaunchPlugins;
use crate::agent_mcp::AgentMcp;
use crate::quotas::{self, AgentQuotaView, QuotaAgent, QuotaSettings, Quotas};
use hub_base::Db;
use hub_base::clock::Clock;
use hub_base::log::Log;
use hub_folders::{FolderView, Folders, Follower};

mod actor;
mod bus;
mod db;
mod leaving;
mod live;
mod mail;
mod marks;
mod notices;
mod owner;
mod recent;
mod rename;
mod reports;
mod returns;
mod runs;
mod stopping;
mod team_mail;
mod teams;
mod view;

pub use actor::asks::{Ask, AskOutcome, HandedBy, WaitsFor};
pub use actor::lead_answers::LeadAnswer;
pub use actor::questions::{Answered, CallId, ToolQuestion};
use bus::Bus;
pub use bus::{BusEvent, DEFAULT_CAPACITY as BUS_CAPACITY, Subscription};
pub(crate) use live::QuotaStop;
pub use mail::Delivered;
pub use notices::{Notice, NoticeKind};
pub use owner::{Caller, LAUNCH_HEADER, Launch};
pub use recent::RecentFolder;
pub(crate) use rename::{MAX_GRAPHEMES, graphemes, normalize};
pub use reports::ReportView;
pub use returns::{Installing, ReturnNote, ReturnNoteKind};
pub use runs::{NewRun, RunSchedule, RunState, RunTo, RunView, ScheduleName, StartedRun};
pub use team_mail::{KeptWhy, MailEnd, MailState, MailStatus, TeamDelivered, TeamMail};
pub use teams::{NewWorker, Reports, Team, TeamMember};

pub(crate) use stopping::STOPPED_AFTER;

#[cfg(test)]
pub(crate) use live::tests as live_tests;
#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
#[path = "quotas_tests/tests.rs"]
mod quotas_tests;

pub const DRIVER_TIMEOUT: Duration = Duration::from_secs(30);

pub const TIMEOUT_REASON: &str = "No reply within 30 seconds.";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionView {
    pub id: String,
    pub agent_id: String,
    pub agent_name: String,
    pub kind_name: String,
    pub agent_session_id: String,
    pub cwd: String,
    pub title: String,
    pub updated_at: i64,
    pub state: SessionState,
    pub turn_running: bool,
    pub background: Vec<BackgroundItem>,
    pub exit_reason: Option<String>,
    pub resumable: Resumable,
    pub agent_status: Status,
    pub agent_hint: Option<String>,
    pub attention: Option<Attention>,
    pub pinned_at: Option<i64>,
    pub last_sent_at: Option<i64>,
    /// `self` for this Hub's own, else the SHA-256 of the launch: the launch itself is a secret.
    pub owner: Option<String>,
    pub returning: bool,
    pub goes_on_later: bool,
    pub return_notes: Vec<ReturnNote>,
    pub folder: FolderView,
    pub lead: Option<TeamMember>,
    pub team: Option<Team>,
    pub report: Option<Reports>,
    pub unread: BTreeMap<String, i64>,
    pub asks: Vec<Ask>,
    pub schedule: Option<ScheduleName>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Attention {
    Done,
    Failed,
}

impl Attention {
    fn from_db(value: &str) -> Option<Attention> {
        match value {
            "done" => Some(Attention::Done),
            "failed" => Some(Attention::Failed),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    Running,
    Waiting,
    Ended,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Resumable {
    pub ok: bool,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Queued {
    pub queue_id: String,
    pub text: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pictures: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mail: Option<Mail>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "command_name"
    )]
    pub command: Option<HubCommand>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub deferred: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<Mail>,
    #[serde(skip)]
    pub note_ids: Vec<String>,
    #[serde(skip)]
    pub of_team: Option<actor::team_mail::OfTeam>,
    #[serde(skip)]
    pub run: Option<String>,
    #[serde(skip)]
    pub is_silent: bool,
    #[serde(skip)]
    pub by_user: bool,
}

impl Queued {
    fn is_from_hub(&self) -> bool {
        self.mail.as_ref().is_some_and(|mail| mail.hub.is_some())
    }

    fn asks_to_go_on(&self) -> bool {
        let news = self.mail.as_ref().and_then(|mail| mail.hub.as_ref());
        news.is_some_and(|news| news.event != HubEvent::Stop && !news.idle)
    }
}
fn command_name<S: Serializer>(cmd: &Option<HubCommand>, s: S) -> Result<S::Ok, S::Error> {
    #[derive(Serialize)]
    struct Named {
        name: &'static str,
    }
    cmd.as_ref()
        .map(|cmd| Named { name: cmd.name() })
        .serialize(s)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub used: u64,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemsView {
    pub items: Vec<Item>,
    pub unavailable: bool,
    pub session: SessionView,
    pub pending: Vec<Request>,
    pub queued: Vec<Queued>,
    pub turn_running: bool,
    pub seq: u64,
    pub model: Option<String>,
    pub mode: Option<String>,
    pub models: Option<Vec<Choice>>,
    pub modes: Option<Vec<Choice>>,
    pub efforts: Option<Vec<Choice>>,
    pub effort: Option<String>,
    pub usage: Option<Usage>,
    pub sending_now: bool,
    pub can_send_now: bool,
}

impl ItemsView {
    fn of_record(items: Vec<Item>, unavailable: bool, session: SessionView, seq: u64) -> ItemsView {
        ItemsView {
            items,
            unavailable,
            session,
            pending: Vec::new(),
            queued: Vec::new(),
            turn_running: false,
            seq,
            model: None,
            mode: None,
            models: None,
            modes: None,
            efforts: None,
            effort: None,
            usage: None,
            sending_now: false,
            can_send_now: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExistingView {
    pub agent_session_id: String,
    pub title: String,
    pub updated_at: Option<i64>,
    pub added: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionError {
    SessionNotFound,
    AgentNotFound,
    RemoveAgentNotFound,
    AgentUnavailable(String),
    AlreadyAdded,
    CwdNotAbsolute(String),
    CwdNotFound(String),
    BadSessionId,
    SessionNotInFolder,
    ListFailed(String),
    SessionEnded,
    StartedElsewhere,
    AlreadyAnswered,
    BadAnswer,
    UnknownModel,
    NoSuchModel { asked: String, known: Vec<String> },
    UnknownMode,
    UnknownEffort,
    ShuttingDown,
    EmptyPrompt,
    BadPictures,
    PictureGone,
    AgentStartFailed(String),
    AgentRejected(String),
    AgentError(String),
    ResumeCwdNotFound(String),
    RequestNotFound,
    UnknownCommand,
    CommandPending(&'static str),
    NotQueued,
    NotCancellable,
    TaskNotStoppable,
    SendNowUnsupported,
    Compacting,
    QuotaPaused,
    BadLead,
    TeamTaken,
    NoSuchReport,
    NotAWorker,
    UserOnly,
    HubUpdating,
    RunNotFound,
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
            SessionError::CwdNotFound(_) | SessionError::ResumeCwdNotFound(_) => "CWD_NOT_FOUND",
            SessionError::BadSessionId => "BAD_SESSION_ID",
            SessionError::SessionNotInFolder => "SESSION_NOT_IN_FOLDER",
            SessionError::ListFailed(_) => "LIST_FAILED",
            SessionError::SessionEnded => "SESSION_ENDED",
            SessionError::StartedElsewhere => "STARTED_ELSEWHERE",
            SessionError::AlreadyAnswered => "ALREADY_ANSWERED",
            SessionError::BadAnswer => "BAD_ANSWER",
            SessionError::UnknownModel | SessionError::NoSuchModel { .. } => "UNKNOWN_MODEL",
            SessionError::UnknownMode => "UNKNOWN_MODE",
            SessionError::UnknownEffort => "UNKNOWN_EFFORT",
            SessionError::ShuttingDown => "SHUTTING_DOWN",
            SessionError::EmptyPrompt => "EMPTY_PROMPT",
            SessionError::BadPictures | SessionError::NoSuchReport => "BAD_REQUEST",
            SessionError::PictureGone => "PICTURE_GONE",
            SessionError::AgentStartFailed(_) => "AGENT_START_FAILED",
            SessionError::AgentRejected(_) => "AGENT_REJECTED",
            SessionError::AgentError(_) => "AGENT_ERROR",
            SessionError::RequestNotFound => "REQUEST_NOT_FOUND",
            SessionError::UnknownCommand => "UNKNOWN_COMMAND",
            SessionError::CommandPending(_) => "COMMAND_PENDING",
            SessionError::NotQueued => "NOT_QUEUED",
            SessionError::NotCancellable => "NOT_CANCELLABLE",
            SessionError::TaskNotStoppable => "TASK_NOT_STOPPABLE",
            SessionError::SendNowUnsupported => "SEND_NOW_UNSUPPORTED",
            SessionError::Compacting => "COMPACTING",
            SessionError::QuotaPaused => "QUOTA_PAUSED",
            SessionError::BadLead => "BAD_LEAD",
            SessionError::TeamTaken => "TEAM_TAKEN",
            SessionError::NotAWorker => "NOT_A_WORKER",
            SessionError::UserOnly => "USER_ONLY",
            SessionError::HubUpdating => "HUB_UPDATING",
            SessionError::RunNotFound => "RUN_NOT_FOUND",
            SessionError::Internal(_) => "INTERNAL",
        }
    }

    pub fn status(&self) -> StatusCode {
        match self {
            SessionError::SessionNotFound
            | SessionError::AgentNotFound
            | SessionError::RemoveAgentNotFound
            | SessionError::SessionNotInFolder
            | SessionError::RequestNotFound
            | SessionError::NotQueued
            | SessionError::RunNotFound => StatusCode::NOT_FOUND,
            SessionError::AgentUnavailable(_)
            | SessionError::AlreadyAdded
            | SessionError::SessionEnded
            | SessionError::StartedElsewhere
            | SessionError::AlreadyAnswered
            | SessionError::ResumeCwdNotFound(_)
            | SessionError::CommandPending(_)
            | SessionError::NotCancellable
            | SessionError::TaskNotStoppable
            | SessionError::SendNowUnsupported
            | SessionError::Compacting
            | SessionError::QuotaPaused
            | SessionError::TeamTaken
            | SessionError::NotAWorker
            | SessionError::UserOnly
            | SessionError::HubUpdating
            | SessionError::PictureGone => StatusCode::CONFLICT,
            SessionError::CwdNotAbsolute(_)
            | SessionError::CwdNotFound(_)
            | SessionError::BadSessionId
            | SessionError::BadAnswer
            | SessionError::UnknownModel
            | SessionError::NoSuchModel { .. }
            | SessionError::UnknownMode
            | SessionError::UnknownEffort
            | SessionError::EmptyPrompt
            | SessionError::BadPictures
            | SessionError::BadLead
            | SessionError::NoSuchReport
            | SessionError::UnknownCommand => StatusCode::BAD_REQUEST,
            SessionError::ListFailed(_)
            | SessionError::AgentStartFailed(_)
            | SessionError::AgentRejected(_)
            | SessionError::AgentError(_) => StatusCode::FAILED_DEPENDENCY,
            SessionError::ShuttingDown => StatusCode::SERVICE_UNAVAILABLE,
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
            SessionError::CwdNotFound(raw) | SessionError::ResumeCwdNotFound(raw) => {
                write!(f, "{raw} doesn't exist or isn't a folder.")
            }
            SessionError::BadSessionId => f.write_str("Not a valid session id."),
            SessionError::SessionNotInFolder => f.write_str("This session isn't in that folder."),
            SessionError::SessionEnded => f.write_str("This session has ended."),
            SessionError::StartedElsewhere => {
                f.write_str("This session was started by another Hub.")
            }
            SessionError::AlreadyAnswered => f.write_str("Already answered."),
            SessionError::BadAnswer => f.write_str("That answer isn't one of the options."),
            SessionError::UnknownModel => f.write_str("Unknown model."),
            SessionError::NoSuchModel { asked, known } if known.is_empty() => {
                write!(f, "Unknown model \"{asked}\". This agent has no models to choose from.")
            }
            SessionError::NoSuchModel { asked, known } => {
                let known = known.join(", ");
                write!(f, "Unknown model \"{asked}\". This agent has: {known}.")
            }
            SessionError::UnknownMode => f.write_str("Unknown mode."),
            SessionError::UnknownEffort => f.write_str("Unknown effort."),
            SessionError::ShuttingDown => f.write_str("Alweice Hub is shutting down."),
            SessionError::EmptyPrompt => f.write_str("Type a message first."),
            SessionError::BadPictures => {
                write!(
                    f,
                    "\"pictures\" must be at most {MAX_PICTURES} different picture ids."
                )
            }
            SessionError::PictureGone => f.write_str("A picture is no longer there. Add it again."),
            SessionError::RequestNotFound => f.write_str("Request not found."),
            SessionError::UnknownCommand => f.write_str("Unknown command."),
            SessionError::NotQueued => f.write_str("Not in the queue."),
            SessionError::NotCancellable => f.write_str("This can't be cancelled."),
            SessionError::CommandPending(noun) => {
                write!(f, "A {noun} is already queued or running")
            }
            SessionError::TaskNotStoppable => f.write_str("This work can't be stopped."),
            SessionError::SendNowUnsupported => {
                f.write_str("This agent can't read messages at once.")
            }
            SessionError::Compacting => f.write_str("The conversation is being compacted."),
            SessionError::QuotaPaused => f.write_str(
                "This agent's plan is almost used up, and going on may cost extra. To go on anyway, choose Use extra usage in the Usage panel.",
            ),
            SessionError::BadLead => f.write_str("This session can't be the lead."),
            SessionError::TeamTaken => f.write_str("Another Hub runs this team now."),
            SessionError::NoSuchReport => f.write_str("There is no report with that number yet."),
            SessionError::NotAWorker => f.write_str("This session is not a worker."),
            SessionError::UserOnly => f.write_str("Only the user can answer this."),
            SessionError::HubUpdating => f.write_str(
                "Alweice Hub is about to update. New work waits until that is over.",
            ),
            SessionError::RunNotFound => f.write_str("Run not found."),
            SessionError::ListFailed(reason)
            | SessionError::AgentStartFailed(reason)
            | SessionError::AgentRejected(reason)
            | SessionError::AgentError(reason) => f.write_str(reason),
            SessionError::Internal(detail) => f.write_str(detail),
        }
    }
}

impl std::error::Error for SessionError {}

pub(crate) fn driver_reason(err: &DriverError) -> String {
    match err {
        DriverError::CliNotFound => "The CLI wasn't found on PATH.".to_string(),
        DriverError::Spawn(why) => format!("Couldn't start the CLI: {why}"),
        DriverError::Protocol(why) => format!("Unexpected reply from the CLI: {why}"),
        DriverError::HistoryMissing => "This session's history is no longer available.".to_string(),
        DriverError::Plugins(why) => format!("Couldn't apply this project's plugins: {why}"),
        DriverError::Variables(why) => format!("Couldn't read this agent's variables: {why}"),
        DriverError::Rejected(_) | DriverError::Exited | DriverError::Io(_) => err.to_string(),
    }
}

#[derive(Clone)]
pub struct Sessions {
    db: Db,
    log: Log,
    clock: Arc<dyn Clock>,
    env: Option<AgentEnv>,
    kinds: Kinds,
    driver_override: Option<Arc<dyn SessionDriver>>,
    bus: Arc<Bus>,
    live: Arc<Mutex<live::Live>>,
    stopping: Arc<tokio::sync::watch::Sender<bool>>,
    marks: Arc<tokio::sync::Mutex<()>>,
    folders: Arc<Folders>,
    quotas: Arc<Quotas>,
    agent_mcp: Option<Arc<AgentMcp>>,
    launch_plugins: Arc<OnceLock<Arc<dyn LaunchPlugins>>>,
    notices: Option<tokio::sync::mpsc::UnboundedSender<Notice>>,
    data_dir: PathBuf,
    taken_over: Arc<tokio::sync::watch::Sender<u64>>,
    tool_wait: Option<Duration>,
    write_backs: Arc<Mutex<rename::WriteBacks>>,
    computer_name: String,
    version: String,
    installing: Installing,
    list_updates: Arc<Mutex<JoinSet<()>>>,
    stopped_after: Duration,
    workers_started: Arc<teams::WorkersStarted>,
    runs_given: Arc<runs::RunsGiven>,
}

impl Sessions {
    #[expect(
        clippy::too_many_arguments,
        reason = "each is a part the core hands over once"
    )]
    pub(crate) fn new(
        db: Db,
        log: Log,
        clock: Arc<dyn Clock>,
        env: Option<AgentEnv>,
        driver_override: Option<Arc<dyn SessionDriver>>,
        git: Option<PathBuf>,
        data_dir: PathBuf,
        kinds: Kinds,
        bus: Arc<Bus>,
    ) -> Sessions {
        let to = bus.clone();
        let folders = Folders::new(db.clone(), git, move |id, folder| {
            to.publish(
                "session.patch",
                Some(id),
                serde_json::json!({ "folder": folder }),
            );
        });
        folders.set_log(log.clone());
        let quotas = Arc::new(Quotas::new(
            log.clone(),
            clock.clone(),
            env.clone(),
            kinds.clone(),
        ));
        Sessions {
            db,
            log,
            clock,
            env,
            kinds,
            driver_override,
            bus,
            folders,
            quotas,
            live: Arc::default(),
            stopping: Arc::new(tokio::sync::watch::Sender::new(false)),
            marks: Arc::default(),
            agent_mcp: None,
            launch_plugins: Arc::default(),
            notices: None,
            data_dir,
            taken_over: Arc::default(),
            tool_wait: None,
            write_backs: Arc::default(),
            computer_name: String::new(),
            version: String::new(),
            installing: Arc::new(|| false),
            list_updates: Arc::default(),
            stopped_after: STOPPED_AFTER,
            workers_started: Arc::default(),
            runs_given: Arc::default(),
        }
    }

    pub(crate) fn with_computer_name(mut self, computer_name: String) -> Sessions {
        self.computer_name = computer_name;
        self
    }

    pub(crate) fn with_version(mut self, version: String) -> Sessions {
        self.version = version;
        self
    }

    pub(crate) fn with_installing(mut self, installing: Installing) -> Sessions {
        self.installing = installing;
        self
    }

    pub(crate) fn with_stopped_after(mut self, stopped_after: Duration) -> Sessions {
        self.stopped_after = stopped_after;
        self
    }

    pub(crate) async fn start_folders(&self, poll: Duration) -> Result<(), SessionError> {
        self.folders.load().await;
        let rows = self.with_db(|conn| db::list(conn)).await?;
        for row in &rows {
            let follower = Follower::Session(row.id.clone());
            self.folders.track(&follower, Path::new(&row.cwd));
        }
        self.folders.set_poll(poll);
        self.folders.spawn();
        Ok(())
    }

    pub(crate) fn start_quotas(self: &Arc<Sessions>, settings: QuotaSettings) {
        quotas::spawn(self, settings);
    }

    pub(crate) async fn agents_with_sessions(&self) -> Result<Vec<QuotaAgent>, SessionError> {
        let rows = self.with_db(|conn| db::list(conn)).await?;
        let mut seen = HashSet::new();
        Ok(rows
            .into_iter()
            .filter(|row| seen.insert(row.agent_id.clone()))
            .map(|row| QuotaAgent {
                id: row.agent_id,
                kind: row.kind,
                dir: row.dir.map(PathBuf::from),
            })
            .collect())
    }

    pub fn with_bus_capacity(self, capacity: usize) -> Sessions {
        self.bus.set_capacity(capacity);
        self
    }

    pub(crate) fn with_agent_mcp(mut self, agent_mcp: Arc<AgentMcp>) -> Sessions {
        self.agent_mcp = Some(agent_mcp);
        self
    }

    pub(crate) fn with_tool_wait(mut self, tool_wait: Option<Duration>) -> Sessions {
        self.tool_wait = tool_wait;
        self
    }

    pub(crate) fn taken_over(&self) -> tokio::sync::watch::Receiver<u64> {
        self.taken_over.subscribe()
    }

    pub fn set_launch_plugins(&self, plugins: Arc<dyn LaunchPlugins>) {
        let _ = self.launch_plugins.set(plugins);
    }

    pub fn folders(&self) -> &Arc<Folders> {
        &self.folders
    }

    pub fn stopping(&self) -> tokio::sync::watch::Receiver<bool> {
        self.stopping.subscribe()
    }

    pub async fn title_of(&self, id: &str) -> Result<Option<String>, SessionError> {
        let key = id.to_string();
        let row = self.with_db(move |conn| db::find(conn, &key)).await?;
        Ok(row.map(|row| row.title))
    }

    pub async fn place_of(&self, id: &str) -> Result<(String, PathBuf), SessionError> {
        let key = id.to_string();
        let row = self.with_db(move |conn| db::find(conn, &key)).await?;
        row.map(|row| (row.agent_id, PathBuf::from(row.cwd)))
            .ok_or(SessionError::SessionNotFound)
    }

    pub fn run(&self) -> &str {
        self.bus.run()
    }

    pub fn seq(&self) -> u64 {
        self.bus.seq()
    }

    pub(crate) fn quotas(&self) -> &Arc<Quotas> {
        &self.quotas
    }

    pub fn quota_views(&self) -> (u64, Vec<AgentQuotaView>) {
        self.quotas.snapshot(|| self.seq())
    }

    pub fn publish(&self, kind: &str, session: Option<&str>, data: serde_json::Value) -> u64 {
        self.bus.publish(kind, session, data)
    }

    pub fn subscribe(&self, since: u64, run: Option<&str>) -> Subscription {
        self.bus.subscribe(since, run)
    }

    async fn with_db<T, F>(&self, f: F) -> Result<T, SessionError>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> Result<T, SessionError> + Send + 'static,
    {
        self.db
            .call(move |conn| Ok(f(conn)))
            .await
            .map_err(SessionError::Internal)?
    }

    pub async fn list(&self) -> Result<(Vec<SessionView>, u64), SessionError> {
        let seq = self.seq();
        let rows = self.with_db(|conn| db::list(conn)).await?;
        let views = self.views(rows).await?;
        let (mut live, ended): (Vec<_>, Vec<_>) = views
            .into_iter()
            .partition(|v| v.state != SessionState::Ended);
        live.extend(ended);
        Ok((live, seq))
    }

    fn env(&self) -> Result<&AgentEnv, SessionError> {
        self.env
            .as_ref()
            .ok_or_else(|| SessionError::Internal(hub_platform::NO_HOME_MESSAGE.to_string()))
    }

    fn driver(&self, kind: &str) -> Option<&dyn SessionDriver> {
        match &self.driver_override {
            Some(driver) => Some(driver.as_ref()),
            None => self.kinds.find(kind).map(|k| k.sessions()),
        }
    }

    async fn usable_agent(&self, env: &AgentEnv, agent_id: &str) -> Result<Record, SessionError> {
        let id = agent_id.to_string();
        let record = self
            .with_db(move |conn| {
                registry::record(conn, &id).map_err(|e| match e {
                    AgentError::NotFound => SessionError::AgentNotFound,
                    other => db::internal(other),
                })
            })
            .await?;
        let (env, kinds, shown) = (env.clone(), self.kinds.clone(), record.clone());
        let agent = off_db(move || registry::show_one(shown, &env, &kinds)).await?;
        if agent.status != Status::Ok {
            return Err(SessionError::AgentUnavailable(
                agent.hint.unwrap_or_default(),
            ));
        }
        Ok(record)
    }

    async fn working_folder(&self, env: &AgentEnv, cwd: &str) -> Result<PathBuf, SessionError> {
        if cwd.is_empty() {
            return Err(SessionError::CwdNotAbsolute(String::new()));
        }
        let (raw, home) = (cwd.to_string(), env.home.clone());
        off_db(move || {
            let path = hub_platform::normalize_dir(&raw, &home)
                .map_err(|_| SessionError::CwdNotAbsolute(raw.clone()))?;
            if path.is_dir() {
                Ok(path)
            } else {
                Err(SessionError::CwdNotFound(raw))
            }
        })
        .await?
    }

    async fn list_existing(
        &self,
        env: &AgentEnv,
        agent: &Record,
        cwd: &Path,
        session: Option<&str>,
    ) -> Result<Vec<ExistingSession>, SessionError> {
        let driver = self.driver(&agent.kind).unwrap_or(&UNSUPPORTED);
        let ctx = AgentCtx {
            env,
            dir: agent.dir.as_deref().map(Path::new),
        };
        let listing = async {
            if let Some(id) = session
                && let Some(found) = self.list_through(id, &agent.id, cwd).await
            {
                return Ok(found);
            }
            driver.list_existing(ctx, cwd).await
        };
        match tokio::time::timeout(DRIVER_TIMEOUT, listing).await {
            Err(_) => Err(SessionError::ListFailed(TIMEOUT_REASON.to_string())),
            Ok(Err(e)) => Err(SessionError::ListFailed(driver_reason(&e))),
            Ok(Ok(sessions)) => Ok(sessions),
        }
    }

    pub async fn existing(
        &self,
        agent_id: &str,
        cwd: &str,
        session: Option<&str>,
    ) -> Result<Vec<ExistingView>, SessionError> {
        let env = self.env()?;
        let agent = self.usable_agent(env, agent_id).await?;
        let folder = self.working_folder(env, cwd).await?;
        let mut found = self.list_existing(env, &agent, &folder, session).await?;
        let id = agent.id.clone();
        let added = self.with_db(move |conn| db::added(conn, &id)).await?;
        found.sort_by(|a, b| newest_first(a.updated_at, b.updated_at));
        Ok(found
            .into_iter()
            .map(|s| ExistingView {
                added: added.contains(&s.agent_session_id),
                agent_session_id: s.agent_session_id,
                title: s.title,
                updated_at: s.updated_at,
            })
            .collect())
    }

    pub async fn import(
        &self,
        agent_id: &str,
        agent_session_id: &str,
        cwd: &str,
        session: Option<&str>,
    ) -> Result<SessionView, SessionError> {
        let env = self.env()?;
        let agent = self.usable_agent(env, agent_id).await?;
        let folder = self.working_folder(env, cwd).await?;
        if !valid_session_id(agent_session_id) {
            return Err(SessionError::BadSessionId);
        }
        let found = self
            .list_existing(env, &agent, &folder, session)
            .await?
            .into_iter()
            .find(|s| s.agent_session_id == agent_session_id)
            .ok_or(SessionError::SessionNotInFolder)?;
        let new = db::NewSession {
            id: ulid::Ulid::new().to_string(),
            agent_id: agent.id,
            agent_session_id: found.agent_session_id,
            cwd: folder.to_string_lossy().into_owned(),
            title: found.title,
            title_by_user: false,
            updated_at: found.updated_at.unwrap_or_else(|| self.clock.now()),
            lead: None,
            schedule: None,
        };
        let row = self.with_db(move |conn| db::insert(conn, &new)).await?;
        let view = self.view(row).await?;
        let data = serde_json::to_value(&view).unwrap_or_default();
        self.publish("session.added", Some(&view.id), data);
        self.quotas.sessions_changed();
        let follower = Follower::Session(view.id.clone());
        self.folders.track(&follower, &folder);
        Ok(view)
    }

    pub async fn items(&self, id: &str) -> Result<ItemsView, SessionError> {
        let mut view = self.recorded_items(id).await?;
        self.name_this_machine(&mut view.items);
        Ok(view)
    }

    async fn recorded_items(&self, id: &str) -> Result<ItemsView, SessionError> {
        while let Some((seq, queued)) = self.queued_for_return(id) {
            let view = if self.is_unsaid(id) {
                self.no_items(id, seq).await?
            } else {
                self.items_in_record(id, seq).await?
            };
            if self.live().is_returning(id) {
                return Ok(ItemsView { queued, ..view });
            }
        }
        if let Some(snapshot) = self.live_items(id).await {
            let key = id.to_string();
            let row = self
                .with_db(move |conn| db::find(conn, &key))
                .await?
                .ok_or(SessionError::SessionNotFound)?;
            return Ok(ItemsView {
                items: snapshot.items,
                unavailable: false,
                session: self.view(row).await?,
                pending: snapshot.pending,
                queued: snapshot.queued,
                turn_running: snapshot.turn_running,
                seq: snapshot.seq,
                model: snapshot.model,
                mode: snapshot.mode,
                models: Some(snapshot.models),
                modes: Some(snapshot.modes),
                efforts: Some(snapshot.efforts),
                effort: snapshot.effort,
                usage: snapshot.usage,
                sending_now: snapshot.sending_now,
                can_send_now: snapshot.can_send_now,
            });
        }
        let mut view = self.items_in_record(id, self.seq()).await?;
        view.items.extend(self.not_sent(id));
        Ok(view)
    }

    async fn items_in_record(&self, id: &str, seq: u64) -> Result<ItemsView, SessionError> {
        let env = self.env()?;
        let key = id.to_string();
        let row = self
            .with_db(move |conn| db::find(conn, &key))
            .await?
            .ok_or(SessionError::SessionNotFound)?;
        self.ended_items(env, row, seq).await
    }

    async fn no_items(&self, id: &str, seq: u64) -> Result<ItemsView, SessionError> {
        let key = id.to_string();
        let row = self
            .with_db(move |conn| db::find(conn, &key))
            .await?
            .ok_or(SessionError::SessionNotFound)?;
        Ok(ItemsView::of_record(
            Vec::new(),
            false,
            self.view(row).await?,
            seq,
        ))
    }

    fn not_sent(&self, id: &str) -> Vec<Item> {
        let live = self.live();
        let ended = live.ended.get(id).into_iter();
        let not_sent = ended.flat_map(|ended| ended.not_sent.iter().cloned());
        not_sent
            .map(|queued| Item::User {
                text: queued.text,
                sent: false,
                mid_turn: false,
                pictures: queued.pictures,
                mail: queued.mail,
                notes: queued.notes,
            })
            .collect()
    }

    async fn ended_items(
        &self,
        env: &AgentEnv,
        row: db::Row,
        seq: u64,
    ) -> Result<ItemsView, SessionError> {
        let ended = |items: Vec<Item>, unavailable: bool, session: SessionView| {
            ItemsView::of_record(items, unavailable, session, seq)
        };
        let Some(driver) = self.driver(&row.kind) else {
            return Ok(ended(Vec::new(), true, self.view(row).await?));
        };
        let ctx = AgentCtx {
            env,
            dir: row.dir.as_deref().map(Path::new),
        };
        let read = driver.history(ctx, &row.agent_session_id, Path::new(&row.cwd));
        let failed = match tokio::time::timeout(DRIVER_TIMEOUT, read).await {
            Ok(Ok(transcript)) => Ok(transcript),
            Ok(Err(DriverError::HistoryMissing)) => Err(None),
            Ok(Err(e)) => Err(Some(driver_reason(&e))),
            Err(_) => Err(Some(TIMEOUT_REASON.to_string())),
        };
        let transcript = match failed {
            Ok(transcript) => transcript,
            Err(reason) => {
                if let Some(reason) = reason {
                    self.log
                        .error(&format!("Couldn't read session {}: {reason}", row.id));
                }
                return Ok(ended(Vec::new(), true, self.view(row).await?));
            }
        };
        let key = row.id.clone();
        let (title, by_user) = (transcript.title, transcript.title_by_user);
        let time = db::TitleTime::FromRecord(transcript.updated_at);
        let (row, written) = self
            .with_db(move |conn| db::take_title(conn, &key, title.as_deref(), by_user, time))
            .await?;
        let view = self.view(row).await?;
        if written {
            let data = serde_json::to_value(&view).unwrap_or_default();
            self.publish("session.updated", Some(&view.id), data);
        }
        Ok(ended(transcript.items, false, view))
    }
}

async fn off_db<T, F>(f: F) -> Result<T, SessionError>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    tokio::task::spawn_blocking(f).await.map_err(db::internal)
}

fn newest_first(a: Option<i64>, b: Option<i64>) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => b.cmp(&a),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}
