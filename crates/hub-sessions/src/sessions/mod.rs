//! The session list: which agent's session, in which working folder, with its title and last
//! change, kept in the `sessions` table. The conversation itself is never stored in the
//! database. An ended session's is read from the agent's own history (through its adapter's
//! `SessionDriver`) each time it is opened; a running session's is what its actor folded from
//! the CLI's events, kept in memory for this run of the core only (`live.rs`, `actor.rs`).
//! Everything that happens to sessions goes out as numbered messages on the bus (`bus.rs`).

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use axum::http::StatusCode;
use hub_agent_base::registry::{self, Record};
use hub_agent_base::session::{
    AgentCtx, BackgroundItem, Choice, DriverError, ExistingSession, HubCommand, Item, MAX_PICTURES,
    Mail, Request, SessionDriver, UNSUPPORTED, valid_session_id,
};
use hub_agent_base::{AgentEnv, AgentError, Kinds, Status};
use rusqlite::Connection;
use serde::{Serialize, Serializer};

use crate::LaunchPlugins;
use crate::agent_mcp::AgentMcp;
use crate::quotas::{self, QuotaAgent, QuotaSettings, Quotas};
use hub_base::Db;
use hub_base::clock::Clock;
use hub_base::log::Log;
use hub_folders::{FolderView, Folders, Follower};

mod actor;
mod bus;
mod db;
mod live;
mod mail;
mod marks;
mod notices;
mod owner;
mod recent;
mod rename;
mod reports;
mod stopping;
mod team_mail;
mod teams;
mod view;

pub use actor::asks::{Ask, AskOutcome, HandedBy, WaitsFor};
pub use actor::lead_answers::LeadAnswer;
pub use actor::questions::{Answered, CallId, ToolQuestion};
use bus::Bus;
pub use bus::{BusEvent, DEFAULT_CAPACITY as BUS_CAPACITY, Subscription};
pub use mail::{Delivered, Reachable};
pub use notices::{Notice, NoticeKind};
pub use owner::{Caller, LAUNCH_HEADER, Launch};
pub use recent::RecentFolder;
pub(crate) use rename::{MAX_GRAPHEMES, graphemes, normalize};
pub use reports::ReportView;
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

/// How long a driver call may take before it is given up (its future is dropped).
pub const DRIVER_TIMEOUT: Duration = Duration::from_secs(30);

/// The reason given when a driver call runs past [`DRIVER_TIMEOUT`].
pub const TIMEOUT_REASON: &str = "No reply within 30 seconds.";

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
    pub state: SessionState,
    /// Whether a turn runs (the agent is answering); always `false` when `state` is `ended`.
    pub turn_running: bool,
    /// The work running in the background of a live session, as its agent last reported it (in
    /// the agent's order); always empty when `state` is `ended`, while it starts, and after a
    /// restart. See [`BackgroundItem`].
    pub background: Vec<BackgroundItem>,
    /// Why the agent's CLI ended by itself in this run of the core; `None` otherwise (ended by
    /// the user, exited with 0, imported, loaded from the database; K35).
    pub exit_reason: Option<String>,
    pub resumable: Resumable,
    /// The agent's status, checked now.
    pub agent_status: Status,
    /// What to do about the agent's status; `None` when it is OK.
    pub agent_hint: Option<String>,
    /// A result not seen yet; `None` once seen. Changed only by `session.patch`.
    pub attention: Option<Attention>,
    /// When the session was pinned (unix seconds); `None` when it is not. Changed only by
    /// `session.patch`.
    pub pinned_at: Option<i64>,
    /// When the agent last read a message typed in the Hub (unix seconds); answers to requests
    /// and prompts it never read do not count. Changed only by
    /// `session.patch`.
    pub last_sent_at: Option<i64>,
    /// Whose the running (or starting) session is: `self` for this Hub's own, else the SHA-256 of
    /// the launch the Hub that started it or took it over was given; `None` once it ended.
    pub owner: Option<String>,
    /// What git says about the working folder (the last known). Changed only by
    /// `session.patch`.
    pub folder: FolderView,
    pub lead: Option<TeamMember>,
    pub team: Option<Team>,
    pub report: Option<Reports>,
    pub unread: BTreeMap<String, i64>,
    pub asks: Vec<Ask>,
}

/// A result of a session not seen yet. JSON: `"done"`, `"failed"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Attention {
    /// A turn ended.
    Done,
    /// A turn ended with an error, or the CLI ended by itself with a reason. A later `Done`
    /// does not replace it.
    Failed,
}

impl Attention {
    /// The value the `sessions` table holds; `None` for anything else.
    fn from_db(value: &str) -> Option<Attention> {
        match value {
            "done" => Some(Attention::Done),
            "failed" => Some(Attention::Failed),
            _ => None,
        }
    }
}

/// Whether a session runs. JSON: `"running"`, `"waiting"`, `"ended"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    /// Its CLI runs (or is starting).
    Running,
    /// Its CLI runs and waits for an answer to a request.
    Waiting,
    Ended,
}

/// Whether a session could be resumed now, and why not. JSON: `{"ok":false,"reason":"…"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Resumable {
    pub ok: bool,
    pub reason: Option<String>,
}

/// A prompt the agent has not read yet, or a Hub command (PRD-21) waiting for the turn before
/// it to end. JSON: `{"queueId":"p2","text":"…"}`; a command also names itself:
/// `{"queueId":"p7","text":"/compact keep x","command":{"name":"compact"}}`; a deferred prompt
/// says so: `{"queueId":"p2","text":"…","deferred":true}`; a prompt with pictures names them:
/// `{"queueId":"p2","text":"…","pictures":["9f86….png"]}`; one another session sent has its
/// `mail`: `{"queueId":"p2","text":"…","mail":{"from":{…},"text":"…"}}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Queued {
    pub queue_id: String,
    /// As typed; for a command, as the user would type it (`/compact keep x`).
    pub text: String,
    /// The ids of its pictures; no `pictures` key when there are none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pictures: Vec<String>,
    /// The mail it is ([`Item::User`]'s `mail`); no `mail` key for what the user typed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mail: Option<Mail>,
    /// The Hub command it is; `None` for a prompt, which has no `command` key.
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "command_name"
    )]
    pub command: Option<HubCommand>,
    /// The agent could not take the prompt back and reads it with the next one; no `deferred`
    /// key when `false`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub deferred: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<Mail>,
    #[serde(skip)]
    pub note_ids: Vec<String>,
    #[serde(skip)]
    pub of_team: Option<actor::team_mail::OfTeam>,
}

/// A queued command as the API shows it: its name only, `{"name":"compact"}`.
fn command_name<S: Serializer>(cmd: &Option<HubCommand>, s: S) -> Result<S::Ok, S::Error> {
    #[derive(Serialize)]
    struct Named {
        name: &'static str,
    }
    cmd.as_ref()
        .map(|cmd| Named { name: cmd.name() })
        .serialize(s)
}

/// The context a live session uses, as its agent reported it last: `used` tokens of `size`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub used: u64,
    pub size: u64,
}

/// An opened session: its conversation, or `unavailable` when it cannot be read. A live
/// session's is what the core holds; an ended one's is read from the agent's history, and its
/// `pending`, `queued`, `turnRunning`, `model`, `mode`, `models`, `modes`, `efforts`, `effort`,
/// `usage`, `sendingNow` and `canSendNow` are empty.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemsView {
    pub items: Vec<Item>,
    pub unavailable: bool,
    pub session: SessionView,
    /// The requests waiting for an answer (ids with the generation prefix).
    pub pending: Vec<Request>,
    pub queued: Vec<Queued>,
    pub turn_running: bool,
    /// Every message up to this one is part of this view.
    pub seq: u64,
    pub model: Option<String>,
    pub mode: Option<String>,
    pub models: Option<Vec<Choice>>,
    pub modes: Option<Vec<Choice>>,
    /// The efforts of the model in use; empty when it has none.
    pub efforts: Option<Vec<Choice>>,
    pub effort: Option<String>,
    /// The usage the agent of a live session reported last; `null` until it reports one.
    pub usage: Option<Usage>,
    /// The agent is being made to read its unread prompts now.
    pub sending_now: bool,
    /// Whether the agent can be made to.
    pub can_send_now: bool,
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
    /// A command to a session whose CLI is not running.
    SessionEnded,
    /// The session runs, and is not the caller's to talk to (`owner.rs`).
    StartedElsewhere,
    /// The request was answered or closed already, or belongs to an earlier start.
    AlreadyAnswered,
    /// The answer does not fit the request.
    BadAnswer,
    UnknownModel,
    NoSuchModel {
        asked: String,
        known: Vec<String>,
    },
    UnknownMode,
    UnknownEffort,
    /// The core is stopping: no session is started any more.
    ShuttingDown,
    /// A prompt with nothing but white space.
    EmptyPrompt,
    /// More pictures than a prompt may have, one twice, or an id that is none.
    BadPictures,
    /// A picture of a prompt is not kept any more.
    PictureGone,
    /// The agent's CLI could not be started; holds the reason ([`driver_reason`], or
    /// [`TIMEOUT_REASON`]).
    AgentStartFailed(String),
    /// The agent refused a command, or did not answer it in time; holds the reason.
    AgentRejected(String),
    /// The agent answered an interrupt, a stop or a `send_now` with an error, or did not do it
    /// in time; holds the reason (DESIGN-05 K128).
    AgentError(String),
    /// Resuming in a working folder that is gone; holds the stored folder.
    ResumeCwdNotFound(String),
    /// No such request in the session.
    RequestNotFound,
    /// No Hub command of that name.
    UnknownCommand,
    /// An exclusive Hub command of the same name is queued or running; holds its noun
    /// (`compaction`).
    CommandPending(&'static str),
    /// Cancelling something not in the queue (sent, dropped, or never there).
    NotQueued,
    /// Cancelling a prompt the agent has not read yet, or a command its spec says cannot be cancelled.
    NotCancellable,
    /// The background work asked to stop is one the agent cannot stop (`stoppable` false).
    TaskNotStoppable,
    /// The agent has no way to read its unread prompts at once.
    SendNowUnsupported,
    /// The agent cannot be made to read while it compacts.
    Compacting,
    /// The agent's work is held back so that it does not spend extra usage (PRD-58).
    QuotaPaused,
    BadLead,
    TeamTaken,
    NoSuchReport,
    NotAWorker,
    UserOnly,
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
            | SessionError::NotQueued => StatusCode::NOT_FOUND,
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
            SessionError::ListFailed(reason)
            | SessionError::AgentStartFailed(reason)
            | SessionError::AgentRejected(reason)
            | SessionError::AgentError(reason) => f.write_str(reason),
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
        DriverError::Plugins(why) => format!("Couldn't apply this project's plugins: {why}"),
        DriverError::Variables(why) => format!("Couldn't read this agent's variables: {why}"),
        DriverError::Rejected(_) | DriverError::Exited | DriverError::Io(_) => err.to_string(),
    }
}

/// The session list, the reads behind it and the live sessions. Shared by the routes as
/// `Arc<Sessions>`; a clone shares everything (the actors hold one).
#[derive(Clone)]
pub struct Sessions {
    db: Db,
    log: Log,
    clock: Arc<dyn Clock>,
    /// `None` when the home folder cannot be found: only what needs no agent works then.
    env: Option<AgentEnv>,
    kinds: Kinds,
    /// When set, every agent's sessions are read through it instead of its adapter's driver.
    driver_override: Option<Arc<dyn SessionDriver>>,
    /// The numbered messages of every session, for this run of the core.
    bus: Arc<Bus>,
    /// The sessions starting or running, and what this run knows of the others.
    live: Arc<Mutex<live::Live>>,
    /// Set once the core stops; the starts in progress watch it.
    stopping: Arc<tokio::sync::watch::Sender<bool>>,
    /// Held while a mark is written, read back and sent (`marks.rs`), so a later `session.patch`
    /// of a mark always holds the newer value.
    marks: Arc<tokio::sync::Mutex<()>>,
    /// The working folders of the sessions in the list, and what git says about them.
    folders: Arc<Folders>,
    /// The latest quota of each agent with a session in the list (DESIGN-17 C3).
    quotas: Arc<Quotas>,
    /// The agent MCP endpoint: each start of an agent gets a launch ticket from it (PRD-24 I6).
    /// `None` starts the agents without it.
    agent_mcp: Option<Arc<AgentMcp>>,
    /// The plugins an agent is given for the project it starts in. Set once at the start of the
    /// core: the plugins send their events through the sessions, so they are made after them.
    /// Until then nothing counts as set.
    launch_plugins: Arc<OnceLock<Arc<dyn LaunchPlugins>>>,
    /// Where the notices go (`notices.rs`); `None` gives none.
    notices: Option<tokio::sync::mpsc::UnboundedSender<Notice>>,
    /// Where the pictures of the prompts are.
    attachments: PathBuf,
    /// Goes up by one when a session gets another owner.
    taken_over: Arc<tokio::sync::watch::Sender<u64>>,
    /// How long every agent waits for a call of a tool, whatever its kind says.
    tool_wait: Option<Duration>,
    /// The names being written back to the agents (`rename.rs`).
    write_backs: Arc<Mutex<rename::WriteBacks>>,
    computer_name: String,
    stopped_after: Duration,
    workers_started: Arc<teams::WorkersStarted>,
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
        attachments: PathBuf,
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
            attachments,
            taken_over: Arc::default(),
            tool_wait: None,
            write_backs: Arc::default(),
            computer_name: String::new(),
            stopped_after: STOPPED_AFTER,
            workers_started: Arc::default(),
        }
    }

    pub(crate) fn with_computer_name(mut self, computer_name: String) -> Sessions {
        self.computer_name = computer_name;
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

    /// Starts the quota service (at the start of the core): it lists the agents with sessions,
    /// then follows what the sessions tell it. Its task holds the sessions weakly.
    pub(crate) fn start_quotas(self: &Arc<Sessions>, settings: QuotaSettings) {
        quotas::spawn(self, settings);
    }

    /// The agents with a session in the list, each once, with their kind and folder.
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

    /// Sets how far a subscriber may fall behind before it is cut off (default 1,024, DESIGN-05
    /// K127). Call it before any `publish` or `subscribe`.
    pub fn with_bus_capacity(self, capacity: usize) -> Sessions {
        self.bus.set_capacity(capacity);
        self
    }

    /// Gives every start of an agent a launch ticket from `agent_mcp` (PRD-24 I6): its key, the
    /// endpoint and the guide. Call it before any session starts.
    pub(crate) fn with_agent_mcp(mut self, agent_mcp: Arc<AgentMcp>) -> Sessions {
        self.agent_mcp = Some(agent_mcp);
        self
    }

    /// Has every agent wait this long for a call of a tool, whatever its kind; `None` leaves it to
    /// the kind. Call it before any session starts.
    pub(crate) fn with_tool_wait(mut self, tool_wait: Option<Duration>) -> Sessions {
        self.tool_wait = tool_wait;
        self
    }

    /// Goes up by one when a session gets another owner.
    pub(crate) fn taken_over(&self) -> tokio::sync::watch::Receiver<u64> {
        self.taken_over.subscribe()
    }

    /// Has every start of an agent take its project's plugins from `plugins`. Call it once,
    /// before any session starts.
    pub fn set_launch_plugins(&self, plugins: Arc<dyn LaunchPlugins>) {
        let _ = self.launch_plugins.set(plugins);
    }

    pub fn folders(&self) -> &Arc<Folders> {
        &self.folders
    }

    /// Whether the core is stopping: turns `true` once [`Sessions::shutdown`] has begun.
    pub fn stopping(&self) -> tokio::sync::watch::Receiver<bool> {
        self.stopping.subscribe()
    }

    /// The title of session `id` as the list holds it now; `None` when it is not in the list.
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

    /// The id of this run of the core (a ULID): a window that saw another run must start over.
    pub fn run(&self) -> &str {
        self.bus.run()
    }

    /// The `seq` of the last message sent; `0` before any.
    pub fn seq(&self) -> u64 {
        self.bus.seq()
    }

    /// The quota service.
    pub(crate) fn quotas(&self) -> &Arc<Quotas> {
        &self.quotas
    }

    /// Sends a message to every subscriber and returns its `seq`.
    pub fn publish(&self, kind: &str, session: Option<&str>, data: serde_json::Value) -> u64 {
        self.bus.publish(kind, session, data)
    }

    /// `hello`, then the messages after `since` (or `resync` when they cannot be given, or `run`
    /// is not this run), then every new one.
    pub fn subscribe(&self, since: u64, run: Option<&str>) -> Subscription {
        self.bus.subscribe(since, run)
    }

    /// Runs `f` on the database; a database failure is [`SessionError::Internal`].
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

    /// Every session in the list: the running ones first, then the ended ones, each newest
    /// change first (the same time: newest id first). With the `seq` taken before anything was
    /// read, so every message after it is newer than the list.
    pub async fn list(&self) -> Result<(Vec<SessionView>, u64), SessionError> {
        let seq = self.seq();
        let rows = self.with_db(|conn| db::list(conn)).await?;
        let views = self.views(rows).await?;
        // Stable: each part keeps the database's order.
        let (mut live, ended): (Vec<_>, Vec<_>) = views
            .into_iter()
            .partition(|v| v.state != SessionState::Ended);
        live.extend(ended);
        Ok((live, seq))
    }

    /// The home folder and PATH agents run with; [`SessionError::Internal`] without a home.
    fn env(&self) -> Result<&AgentEnv, SessionError> {
        self.env
            .as_ref()
            .ok_or_else(|| SessionError::Internal(hub_platform::NO_HOME_MESSAGE.to_string()))
    }

    /// The driver that reads `kind`'s sessions; `None` for a kind this version does not have.
    fn driver(&self, kind: &str) -> Option<&dyn SessionDriver> {
        match &self.driver_override {
            Some(driver) => Some(driver.as_ref()),
            None => self.kinds.find(kind).map(|k| k.sessions()),
        }
    }

    /// The agent's record, when it exists and its status (checked now) is OK.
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

    /// The working folder asked for, normalized; it must be an existing folder.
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

    /// The agent's sessions in `cwd` (in no particular order): asked of the running session
    /// `session` when it can tell, else of the agent's driver. `session` is only a hint, so a
    /// wrong one costs time and never changes the answer.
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

    /// The sessions an agent has in a working folder, newest change first (unknown times last),
    /// each marked with whether it is already in the list. `session` is a session of the list to
    /// ask, when it runs with this agent in this folder.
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
        // Stable: sessions with the same time keep the driver's order.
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

    /// Puts one of the agent's existing sessions in `cwd` in the list, with the title and time
    /// the agent gives it. `session` is as for [`existing`](Self::existing). Sends
    /// `session.added`.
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
        };
        let row = self.with_db(move |conn| db::insert(conn, &new)).await?;
        let view = self.view(row).await?;
        let data = serde_json::to_value(&view).unwrap_or_default();
        self.publish("session.added", Some(&view.id), data);
        self.quotas.sessions_changed();
        // After `session.added`: its folder's first `session.patch` must not come before it.
        let follower = Follower::Session(view.id.clone());
        self.folders.track(&follower, &folder);
        Ok(view)
    }

    /// Opens a session. A running one: what its actor holds (once its start is over, K23); the
    /// history is not read. An ended one: its conversation, read now from the agent's own
    /// history; the agent's status is not checked first; when the history cannot be read the
    /// session is `unavailable`. The time the history holds replaces the stored one, and its
    /// title is taken by the rule of `db::take_title` (a name the user gave is kept over a title
    /// the agent made up); a change is sent as `session.updated`.
    pub async fn items(&self, id: &str) -> Result<ItemsView, SessionError> {
        let mut view = self.recorded_items(id).await?;
        self.name_this_machine(&mut view.items);
        Ok(view)
    }

    async fn recorded_items(&self, id: &str) -> Result<ItemsView, SessionError> {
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
        let env = self.env()?;
        let seq = self.seq();
        let key = id.to_string();
        let row = self
            .with_db(move |conn| db::find(conn, &key))
            .await?
            .ok_or(SessionError::SessionNotFound)?;
        self.ended_items(env, row, seq).await
    }

    /// An ended session's conversation, from the agent's history; `seq` was taken before.
    async fn ended_items(
        &self,
        env: &AgentEnv,
        row: db::Row,
        seq: u64,
    ) -> Result<ItemsView, SessionError> {
        let ended = |items: Vec<Item>, unavailable: bool, session: SessionView| ItemsView {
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
        };
        // A kind this version does not have: as if its history were gone.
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

/// Runs `f` on a blocking thread, away from the database connection.
async fn off_db<T, F>(f: F) -> Result<T, SessionError>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    tokio::task::spawn_blocking(f).await.map_err(db::internal)
}

/// Newest first, unknown times last.
fn newest_first(a: Option<i64>, b: Option<i64>) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => b.cmp(&a),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}
