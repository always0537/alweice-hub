//! The SQL of the session list. Synchronous; run through `Db::call`.

use std::collections::HashSet;

use hub_agent::AgentError;
use hub_agent::registry;
use rusqlite::{Connection, ErrorCode, OptionalExtension, TransactionBehavior, params};

use super::SessionError;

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
    /// `done`, `failed` or `None` (see [`Marks`]).
    #[allow(dead_code)]
    pub attention: Option<String>,
    #[allow(dead_code)]
    pub pinned_at: Option<i64>,
    #[allow(dead_code)]
    pub last_sent_at: Option<i64>,
}

const SELECT: &str = "SELECT s.id, s.agent_id, a.name, a.kind, a.dir, s.agent_session_id, s.cwd,
        s.title, s.updated_at, s.attention, s.pinned_at, s.last_sent_at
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
        attention: r.get(9)?,
        pinned_at: r.get(10)?,
        last_sent_at: r.get(11)?,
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

/// Removes one session from the list, with where it was resumed, in one transaction.
pub(super) fn delete(conn: &mut Connection, id: &str) -> Result<(), SessionError> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(internal)?;
    tx.execute("DELETE FROM session_resumes WHERE session_id = ?1", [id])
        .map_err(internal)?;
    match tx
        .execute("DELETE FROM sessions WHERE id = ?1", [id])
        .map_err(internal)?
    {
        // Dropping the transaction rolls it back.
        0 => Err(SessionError::SessionNotFound),
        _ => tx.commit().map_err(internal),
    }
}

/// Notes that a session was resumed when its history had `position` items.
pub(super) fn add_resume(conn: &Connection, id: &str, position: usize) -> Result<(), SessionError> {
    let position = i64::try_from(position).map_err(internal)?;
    conn.execute(
        "INSERT INTO session_resumes (session_id, position) VALUES (?1, ?2)",
        params![id, position],
    )
    .map_err(internal)?;
    Ok(())
}

/// Where a session was resumed: the positions, smallest first (the same one: oldest first).
pub(super) fn resumes(conn: &Connection, id: &str) -> Result<Vec<usize>, SessionError> {
    let mut stmt = conn
        .prepare(
            "SELECT position FROM session_resumes WHERE session_id = ?1 ORDER BY position, rowid",
        )
        .map_err(internal)?;
    stmt.query_map([id], |r| r.get::<_, i64>(0))
        .map_err(internal)?
        .map(|position| {
            let position = position.map_err(internal)?;
            usize::try_from(position.max(0)).map_err(internal)
        })
        .collect()
}

/// Removes an agent and its sessions together; returns the ids of the sessions removed.
pub(super) fn remove_agent(
    conn: &mut Connection,
    agent_id: &str,
) -> Result<Vec<String>, SessionError> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(internal)?;
    let ids = {
        let mut stmt = tx
            .prepare("SELECT id FROM sessions WHERE agent_id = ?1 ORDER BY id")
            .map_err(internal)?;
        stmt.query_map([agent_id], |r| r.get(0))
            .map_err(internal)?
            .collect::<rusqlite::Result<Vec<String>>>()
            .map_err(internal)?
    };
    tx.execute(
        "DELETE FROM session_resumes WHERE session_id IN
             (SELECT id FROM sessions WHERE agent_id = ?1)",
        params![agent_id],
    )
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
    tx.commit().map_err(internal)?;
    Ok(ids)
}

/// The agent session ids of this agent already in the list.
pub(super) fn added(conn: &Connection, agent_id: &str) -> Result<HashSet<String>, SessionError> {
    let mut stmt = conn
        .prepare("SELECT agent_session_id FROM sessions WHERE agent_id = ?1")
        .map_err(internal)?;
    stmt.query_map([agent_id], |r| r.get(0))
        .map_err(internal)?
        .collect::<rusqlite::Result<HashSet<String>>>()
        .map_err(internal)
}

/// A session to put in the list.
pub(super) struct NewSession {
    pub id: String,
    pub agent_id: String,
    pub agent_session_id: String,
    pub cwd: String,
    pub title: String,
    pub updated_at: i64,
}

/// Adds a session, checking in the same transaction that its agent still exists (so an agent
/// removed meanwhile leaves no orphan) and that it is not in the list yet.
pub(super) fn insert(conn: &mut Connection, new: &NewSession) -> Result<Row, SessionError> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(internal)?;
    let agent_exists: bool = tx
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM agents WHERE id = ?1)",
            [&new.agent_id],
            |r| r.get(0),
        )
        .map_err(internal)?;
    if !agent_exists {
        return Err(SessionError::AgentNotFound);
    }
    let result = tx.execute(
        "INSERT INTO sessions (id, agent_id, agent_session_id, cwd, title, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            new.id,
            new.agent_id,
            new.agent_session_id,
            new.cwd,
            new.title,
            new.updated_at
        ],
    );
    match result {
        Ok(_) => {}
        Err(rusqlite::Error::SqliteFailure(e, _)) if e.code == ErrorCode::ConstraintViolation => {
            return Err(SessionError::AlreadyAdded);
        }
        Err(e) => return Err(internal(e)),
    }
    let row = find(&tx, &new.id)?.ok_or_else(|| internal("the new session was not stored"))?;
    tx.commit().map_err(internal)?;
    Ok(row)
}

/// Writes the title and time a session's record holds (`None`: leave that column) and returns
/// the row as it is now; `SessionNotFound` when it is gone.
pub(super) fn update(
    conn: &Connection,
    id: &str,
    title: Option<&str>,
    updated_at: Option<i64>,
) -> Result<Row, SessionError> {
    let changed = conn
        .execute(
            "UPDATE sessions SET title = COALESCE(?2, title), updated_at = COALESCE(?3, updated_at)
             WHERE id = ?1",
            params![id, title, updated_at],
        )
        .map_err(internal)?;
    if changed == 0 {
        return Err(SessionError::SessionNotFound);
    }
    find(conn, id)?.ok_or(SessionError::SessionNotFound)
}

/// A session's marks as a write left them (`RETURNING`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(dead_code)]
pub(super) struct Marks {
    /// `done`, `failed` or `None`.
    pub attention: Option<String>,
    pub pinned_at: Option<i64>,
    pub last_sent_at: Option<i64>,
}

/// Runs one `UPDATE … RETURNING attention, pinned_at, last_sent_at`: the marks it left, or
/// `None` when it changed no row.
#[allow(dead_code)]
fn write_marks(
    conn: &Connection,
    sql: &str,
    params: impl rusqlite::Params,
) -> Result<Option<Marks>, SessionError> {
    conn.query_row(sql, params, |r| {
        Ok(Marks {
            attention: r.get(0)?,
            pinned_at: r.get(1)?,
            last_sent_at: r.get(2)?,
        })
    })
    .optional()
    .map_err(internal)
}

/// A turn ended: `done`, unless the session already has a `failed` not seen. `None`: no such
/// session.
#[allow(dead_code)]
pub(super) fn mark_done(conn: &Connection, id: &str) -> Result<Option<Marks>, SessionError> {
    write_marks(
        conn,
        "UPDATE sessions
         SET attention = CASE WHEN attention = 'failed' THEN 'failed' ELSE 'done' END
         WHERE id = ?1 RETURNING attention, pinned_at, last_sent_at",
        [id],
    )
}

/// A turn ended with an error, or the CLI ended by itself with a reason. `None`: no such
/// session.
#[allow(dead_code)]
pub(super) fn mark_failed(conn: &Connection, id: &str) -> Result<Option<Marks>, SessionError> {
    write_marks(
        conn,
        "UPDATE sessions SET attention = 'failed'
         WHERE id = ?1 RETURNING attention, pinned_at, last_sent_at",
        [id],
    )
}

/// A prompt typed in the Hub reached the agent at `now`. `None`: no such session.
#[allow(dead_code)]
pub(super) fn note_sent(
    conn: &Connection,
    id: &str,
    now: i64,
) -> Result<Option<Marks>, SessionError> {
    write_marks(
        conn,
        "UPDATE sessions SET last_sent_at = ?2
         WHERE id = ?1 RETURNING attention, pinned_at, last_sent_at",
        params![id, now],
    )
}

/// Pins the session at `now`. `None`: no such session, or it was pinned already (its time
/// stays).
#[allow(dead_code)]
pub(super) fn pin(conn: &Connection, id: &str, now: i64) -> Result<Option<Marks>, SessionError> {
    write_marks(
        conn,
        "UPDATE sessions SET pinned_at = COALESCE(pinned_at, ?2)
         WHERE id = ?1 AND pinned_at IS NULL RETURNING attention, pinned_at, last_sent_at",
        params![id, now],
    )
}

/// Unpins the session. `None`: no such session, or it was not pinned.
#[allow(dead_code)]
pub(super) fn unpin(conn: &Connection, id: &str) -> Result<Option<Marks>, SessionError> {
    write_marks(
        conn,
        "UPDATE sessions SET pinned_at = NULL
         WHERE id = ?1 AND pinned_at IS NOT NULL RETURNING attention, pinned_at, last_sent_at",
        [id],
    )
}

/// The result was seen. `None`: no such session, or it had nothing to see.
#[allow(dead_code)]
pub(super) fn clear_attention(conn: &Connection, id: &str) -> Result<Option<Marks>, SessionError> {
    write_marks(
        conn,
        "UPDATE sessions SET attention = NULL
         WHERE id = ?1 AND attention IS NOT NULL RETURNING attention, pinned_at, last_sent_at",
        [id],
    )
}
