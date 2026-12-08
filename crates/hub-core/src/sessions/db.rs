//! The SQL of the session list. Synchronous; run through `Db::call`.

use hub_agent::AgentError;
use hub_agent::adapters;
use hub_agent::registry;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use super::{SessionError, SessionView};

/// A `sessions` row joined with its agent.
#[derive(Debug, Clone)]
pub(super) struct Row {
    pub id: String,
    pub agent_id: String,
    pub agent_name: String,
    pub kind: String,
    /// The agent's folder; `None` for its kind's default folder.
    pub dir: Option<String>,
    pub agent_session_id: String,
    pub cwd: String,
    pub title: String,
    pub updated_at: i64,
}

impl Row {
    pub fn view(&self) -> SessionView {
        SessionView {
            id: self.id.clone(),
            agent_id: self.agent_id.clone(),
            agent_name: self.agent_name.clone(),
            kind_name: adapters::find(&self.kind)
                .map_or_else(|| self.kind.clone(), |k| k.kind_name().to_string()),
            agent_session_id: self.agent_session_id.clone(),
            cwd: self.cwd.clone(),
            title: self.title.clone(),
            updated_at: self.updated_at,
        }
    }
}

const SELECT: &str = "SELECT s.id, s.agent_id, a.name, a.kind, a.dir, s.agent_session_id, s.cwd,
        s.title, s.updated_at
    FROM sessions s JOIN agents a ON a.id = s.agent_id";

fn row_of(r: &rusqlite::Row) -> rusqlite::Result<Row> {
    Ok(Row {
        id: r.get(0)?,
        agent_id: r.get(1)?,
        agent_name: r.get(2)?,
        kind: r.get(3)?,
        dir: r.get(4)?,
        agent_session_id: r.get(5)?,
        cwd: r.get(6)?,
        title: r.get(7)?,
        updated_at: r.get(8)?,
    })
}

pub(super) fn internal(e: impl std::fmt::Display) -> SessionError {
    SessionError::Internal(e.to_string())
}

/// Every session, newest change first (ties: newest id first).
pub(super) fn list(conn: &Connection) -> Result<Vec<Row>, SessionError> {
    let mut stmt = conn
        .prepare(&format!("{SELECT} ORDER BY s.updated_at DESC, s.id DESC"))
        .map_err(internal)?;
    stmt.query_map([], row_of)
        .map_err(internal)?
        .collect::<rusqlite::Result<Vec<Row>>>()
        .map_err(internal)
}

/// The session with this id, if it and its agent exist.
pub(super) fn find(conn: &Connection, id: &str) -> Result<Option<Row>, SessionError> {
    conn.query_row(&format!("{SELECT} WHERE s.id = ?1"), [id], row_of)
        .optional()
        .map_err(internal)
}

/// Removes one session from the list.
pub(super) fn delete(conn: &Connection, id: &str) -> Result<(), SessionError> {
    match conn
        .execute("DELETE FROM sessions WHERE id = ?1", [id])
        .map_err(internal)?
    {
        0 => Err(SessionError::SessionNotFound),
        _ => Ok(()),
    }
}

/// Removes an agent and its sessions together.
pub(super) fn remove_agent(conn: &mut Connection, agent_id: &str) -> Result<(), SessionError> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(internal)?;
    tx.execute(
        "DELETE FROM sessions WHERE agent_id = ?1",
        params![agent_id],
    )
    .map_err(internal)?;
    registry::remove(&tx, agent_id).map_err(|e| match e {
        AgentError::NotFound => SessionError::RemoveAgentNotFound,
        other => internal(other),
    })?;
    tx.commit().map_err(internal)
}
