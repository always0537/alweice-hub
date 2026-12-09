//! The session list: which agent's session, in which working folder, with its title and last
//! change, kept in the `sessions` table. The conversation itself is never stored; it is read
//! from the agent's own history (through its adapter's `SessionDriver`) each time a session is
//! opened.

use std::cmp::Ordering;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::http::StatusCode;
use hub_agent::registry::{self, Record};
use hub_agent::session::{
    AgentCtx, DriverError, ExistingSession, Item, SessionDriver, UNSUPPORTED, valid_session_id,
};
use hub_agent::{AgentEnv, AgentError, Status, adapters};
use rusqlite::Connection;
use serde::Serialize;

use crate::clock::Clock;
use crate::log::Log;
use crate::server::Db;

mod bus;
mod db;

use bus::Bus;
pub use bus::{BusEvent, Subscription};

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

/// The session list and the reads behind it. Shared by the routes as `Arc<Sessions>`.
pub struct Sessions {
    db: Db,
    log: Log,
    clock: Arc<dyn Clock>,
    /// `None` when the home folder cannot be found: only what needs no agent works then.
    env: Option<AgentEnv>,
    /// When set, every agent's sessions are read through it instead of its adapter's driver.
    driver_override: Option<Arc<dyn SessionDriver>>,
    /// The numbered messages of every session, for this run of the core.
    bus: Arc<Bus>,
}

impl Sessions {
    pub(crate) fn new(
        db: Db,
        log: Log,
        clock: Arc<dyn Clock>,
        env: Option<AgentEnv>,
        driver_override: Option<Arc<dyn SessionDriver>>,
    ) -> Sessions {
        Sessions {
            db,
            log,
            clock,
            env,
            driver_override,
            bus: Arc::new(Bus::new()),
        }
    }

    /// Sets how far a subscriber may fall behind before it is cut off (default 1,024, DESIGN-05
    /// K127). Call it before any `publish` or `subscribe`.
    pub fn with_bus_capacity(self, capacity: usize) -> Sessions {
        self.bus.set_capacity(capacity);
        self
    }

    /// The id of this run of the core (a ULID): a window that saw another run must start over.
    pub fn run(&self) -> &str {
        self.bus.run()
    }

    /// The `seq` of the last message sent; `0` before any.
    pub fn seq(&self) -> u64 {
        self.bus.seq()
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

    /// Every session in the list, newest change first.
    pub async fn list(&self) -> Result<Vec<SessionView>, SessionError> {
        let rows = self.with_db(|conn| db::list(conn)).await?;
        Ok(rows.iter().map(db::Row::view).collect())
    }

    /// Takes a session off the list; the agent's own record of it is not touched.
    pub async fn delete(&self, id: &str) -> Result<(), SessionError> {
        let id = id.to_string();
        self.with_db(move |conn| db::delete(conn, &id)).await
    }

    /// Removes an agent together with its sessions in the list. Nothing in the agent's folder
    /// is touched.
    pub async fn remove_agent(&self, agent_id: &str) -> Result<(), SessionError> {
        let agent_id = agent_id.to_string();
        self.with_db(move |conn| db::remove_agent(conn, &agent_id))
            .await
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
            None => adapters::find(kind).map(|k| k.sessions()),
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
        let (env, shown) = (env.clone(), record.clone());
        let agent = off_db(move || registry::show(vec![shown], &env).remove(0)).await?;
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

    /// The agent's sessions in `cwd`, as its driver lists them (in no particular order).
    async fn list_existing(
        &self,
        env: &AgentEnv,
        agent: &Record,
        cwd: &Path,
    ) -> Result<Vec<ExistingSession>, SessionError> {
        let driver = self.driver(&agent.kind).unwrap_or(&UNSUPPORTED);
        let ctx = AgentCtx {
            env,
            dir: agent.dir.as_deref().map(Path::new),
        };
        match tokio::time::timeout(DRIVER_TIMEOUT, driver.list_existing(ctx, cwd)).await {
            Err(_) => Err(SessionError::ListFailed(TIMEOUT_REASON.to_string())),
            Ok(Err(e)) => Err(SessionError::ListFailed(driver_reason(&e))),
            Ok(Ok(sessions)) => Ok(sessions),
        }
    }

    /// The sessions an agent has in a working folder, newest change first (unknown times last),
    /// each marked with whether it is already in the list.
    pub async fn existing(
        &self,
        agent_id: &str,
        cwd: &str,
    ) -> Result<Vec<ExistingView>, SessionError> {
        let env = self.env()?;
        let agent = self.usable_agent(env, agent_id).await?;
        let folder = self.working_folder(env, cwd).await?;
        let mut found = self.list_existing(env, &agent, &folder).await?;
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
    /// the agent gives it.
    pub async fn import(
        &self,
        agent_id: &str,
        agent_session_id: &str,
        cwd: &str,
    ) -> Result<SessionView, SessionError> {
        let env = self.env()?;
        let agent = self.usable_agent(env, agent_id).await?;
        let folder = self.working_folder(env, cwd).await?;
        if !valid_session_id(agent_session_id) {
            return Err(SessionError::BadSessionId);
        }
        let found = self
            .list_existing(env, &agent, &folder)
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
            updated_at: found.updated_at.unwrap_or_else(|| self.clock.now()),
        };
        let row = self.with_db(move |conn| db::insert(conn, &new)).await?;
        Ok(row.view())
    }

    /// Opens a session: its conversation, read now from the agent's own history. The agent's
    /// status is not checked first; when the history cannot be read the session is
    /// `unavailable`. The title and time the history holds replace the stored ones.
    pub async fn items(&self, id: &str) -> Result<ItemsView, SessionError> {
        let env = self.env()?;
        let key = id.to_string();
        let row = self
            .with_db(move |conn| db::find(conn, &key))
            .await?
            .ok_or(SessionError::SessionNotFound)?;
        let unavailable = |row: &db::Row| ItemsView {
            items: Vec::new(),
            unavailable: true,
            session: row.view(),
        };
        // A kind this version does not have: as if its history were gone.
        let Some(driver) = self.driver(&row.kind) else {
            return Ok(unavailable(&row));
        };
        let ctx = AgentCtx {
            env,
            dir: row.dir.as_deref().map(Path::new),
        };
        let read = driver.history(ctx, &row.agent_session_id, Path::new(&row.cwd));
        let transcript = match tokio::time::timeout(DRIVER_TIMEOUT, read).await {
            Ok(Ok(transcript)) => transcript,
            Ok(Err(DriverError::HistoryMissing)) => return Ok(unavailable(&row)),
            Ok(Err(e)) => {
                self.log.error(&format!(
                    "Couldn't read session {}: {}",
                    row.id,
                    driver_reason(&e)
                ));
                return Ok(unavailable(&row));
            }
            Err(_) => {
                self.log.error(&format!(
                    "Couldn't read session {}: {TIMEOUT_REASON}",
                    row.id
                ));
                return Ok(unavailable(&row));
            }
        };
        let title = transcript.title.filter(|t| *t != row.title);
        let updated_at = transcript.updated_at.filter(|t| *t != row.updated_at);
        let session = if title.is_none() && updated_at.is_none() {
            row.view()
        } else {
            let key = row.id.clone();
            self.with_db(move |conn| db::update(conn, &key, title.as_deref(), updated_at))
                .await?
                .view()
        };
        Ok(ItemsView {
            items: transcript.items,
            unavailable: false,
            session,
        })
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
