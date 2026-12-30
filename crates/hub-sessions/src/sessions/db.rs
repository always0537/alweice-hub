//! The SQL of the session list. Synchronous; run through `Db::call`.

use std::collections::HashSet;

use hub_agent_base::AgentError;
use hub_agent_base::registry;
use rusqlite::types::Type;
use rusqlite::{Connection, ErrorCode, OptionalExtension, TransactionBehavior, params};

use super::SessionError;
use super::recent;
use super::rename::normalize;
use super::team_mail::Unread;
use super::teams::{self, Now, Reports, Team, TeamMember};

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
    pub attention: Option<String>,
    pub pinned_at: Option<i64>,
    pub last_sent_at: Option<i64>,
    pub lead: Option<TeamMember>,
    pub team: Option<Team>,
    pub report: Option<Reports>,
    pub unread: Unread,
}

const SELECT: &str = "SELECT s.id, s.agent_id, a.name, a.kind, a.dir, s.agent_session_id, s.cwd,
        s.title, s.updated_at, s.attention, s.pinned_at, s.last_sent_at,
        w.lead, w.lead_hub, w.lead_title, w.lead_machine, w.no, w.read,
        t.hub, t.held,
        (SELECT json_group_array(json_object('session', e.worker, 'hub', e.hub,
                'title', e.title, 'machine', e.machine) ORDER BY e.rowid)
            FROM team_elsewhere e WHERE e.lead = t.lead),
        (SELECT json_group_object(m.sender, m.unread) FROM (
            SELECT sender, count(*) AS unread FROM team_mail
            WHERE session = s.id AND json_extract(mail, '$.kind') IS NOT 'report'
            GROUP BY sender) m)
    FROM sessions s JOIN agents a ON a.id = s.agent_id
    LEFT JOIN workers w ON w.session = s.id
    LEFT JOIN teams t ON t.lead = s.id";

fn row_of(r: &rusqlite::Row) -> rusqlite::Result<Row> {
    let (mut lead, mut report, mut team) = (None, None, None);
    if let Some(session) = r.get(12)? {
        lead = Some(TeamMember {
            session,
            hub: r.get(13)?,
            title: r.get(14)?,
            machine: r.get(15)?,
        });
        report = Some(Reports {
            no: r.get(16)?,
            read: r.get(17)?,
        });
    }
    if let Some(hub) = r.get(18)? {
        let elsewhere: String = r.get(20)?;
        team = Some(Team {
            hub,
            held: r.get(19)?,
            elsewhere: serde_json::from_str(&elsewhere)
                .map_err(|e| rusqlite::Error::FromSqlConversionFailure(20, Type::Text, e.into()))?,
        });
    }
    let unread: String = r.get(21)?;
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
        lead,
        team,
        report,
        unread: serde_json::from_str(&unread)
            .map_err(|e| rusqlite::Error::FromSqlConversionFailure(21, Type::Text, e.into()))?,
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
pub(super) fn delete(conn: &mut Connection, id: &str) -> Result<(), SessionError> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(internal)?;
    match tx
        .execute("DELETE FROM sessions WHERE id = ?1", [id])
        .map_err(internal)?
    {
        // Dropping the transaction rolls it back.
        0 => Err(SessionError::SessionNotFound),
        _ => {
            teams::delete_rows(&tx, id)?;
            tx.commit().map_err(internal)
        }
    }
}

/// No name by the user and no pin: what a session must have none of to be replaced. For the
/// `sessions` table; `agents` has neither column.
const UNMARKED: &str = "title_by_user = 0 AND pinned_at IS NULL";

/// The session with this id, unless the user named or pinned it.
pub(super) fn find_unmarked(conn: &Connection, id: &str) -> Result<Option<Row>, SessionError> {
    conn.query_row(
        &format!("{SELECT} WHERE s.id = ?1 AND {UNMARKED}"),
        [id],
        row_of,
    )
    .optional()
    .map_err(internal)
}

/// Removes one session from the list, unless the user named or pinned it; whether it did.
pub(super) fn delete_unmarked(conn: &mut Connection, id: &str) -> Result<bool, SessionError> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(internal)?;
    let deleted = tx
        .execute(
            &format!("DELETE FROM sessions WHERE id = ?1 AND {UNMARKED}"),
            [id],
        )
        .map_err(internal)?
        > 0;
    if deleted {
        teams::delete_rows(&tx, id)?;
    }
    tx.commit().map_err(internal)?;
    Ok(deleted)
}

/// Removes an agent, its sessions and its recent folders together; returns the ids of the
/// sessions removed.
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
        "DELETE FROM sessions WHERE agent_id = ?1",
        params![agent_id],
    )
    .map_err(internal)?;
    tx.execute(
        "DELETE FROM recent_folders WHERE agent_id = ?1",
        params![agent_id],
    )
    .map_err(internal)?;
    for id in &ids {
        teams::delete_rows(&tx, id)?;
    }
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
    pub title_by_user: bool,
    pub updated_at: i64,
    pub lead: Option<TeamMember>,
}

/// Adds a session, checking in the same transaction that its agent still exists (so an agent
/// removed meanwhile leaves no orphan) and that it is not in the list yet. Puts its folder first in
/// the agent's recent folders in the same transaction.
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
        "INSERT INTO sessions (id, agent_id, agent_session_id, cwd, title, title_by_user, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            new.id,
            new.agent_id,
            new.agent_session_id,
            new.cwd,
            new.title,
            new.title_by_user,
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
    if let Some(lead) = &new.lead {
        teams::set_lead(&tx, &new.id, Some(lead), Now::default())?;
    }
    recent::record(&tx, &new.agent_id, &new.cwd)?;
    let row = find(&tx, &new.id)?.ok_or_else(|| internal("the new session was not stored"))?;
    tx.commit().map_err(internal)?;
    Ok(row)
}

/// Sets the time of a session's last change and returns the row as it is now;
/// `SessionNotFound` when it is gone.
pub(super) fn touch(conn: &Connection, id: &str, now: i64) -> Result<Row, SessionError> {
    let changed = conn
        .execute(
            "UPDATE sessions SET updated_at = ?2 WHERE id = ?1",
            params![id, now],
        )
        .map_err(internal)?;
    if changed == 0 {
        return Err(SessionError::SessionNotFound);
    }
    find(conn, id)?.ok_or(SessionError::SessionNotFound)
}

/// Gives a session without a title the one its first prompt makes. `None`: it has a title
/// already (or is gone), and nothing was written.
pub(super) fn title_if_untitled(
    conn: &Connection,
    id: &str,
    title: &str,
    now: i64,
) -> Result<Option<Row>, SessionError> {
    let changed = conn
        .execute(
            "UPDATE sessions SET title = ?2, updated_at = ?3 WHERE id = ?1 AND title = ''",
            params![id, title, now],
        )
        .map_err(internal)?;
    if changed == 0 {
        return Ok(None);
    }
    find(conn, id)
}

/// The time to store when an agent's title is taken.
#[derive(Debug, Clone, Copy)]
pub(super) enum TitleTime {
    /// A running session: this time, only when the title is taken.
    NowIfTaken(i64),
    /// An ended session read again: the time its record holds, whether the title is taken or
    /// not (`None`: the record has none).
    FromRecord(Option<i64>),
}

/// Takes a title the agent gave a session, unless the user named the session and the agent
/// made this title up (ADR-30-1). A title the user gave (`by_user`) is always taken and marks
/// the name as the user's; the same title by the user only sets that mark. Returns the row as it
/// is now and whether its title or time was written (setting only the mark is not a write).
pub(super) fn take_title(
    conn: &mut Connection,
    id: &str,
    title: Option<&str>,
    by_user: bool,
    time: TitleTime,
) -> Result<(Row, bool), SessionError> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(internal)?;
    let (current, named_by_user): (String, bool) = tx
        .query_row(
            "SELECT title, title_by_user FROM sessions WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(internal)?
        .ok_or(SessionError::SessionNotFound)?;
    let title = title.filter(|t| !t.is_empty());
    let taken = title.filter(|t| *t != current && (by_user || !named_by_user));
    if by_user && title.is_some() && !named_by_user {
        tx.execute("UPDATE sessions SET title_by_user = 1 WHERE id = ?1", [id])
            .map_err(internal)?;
    }
    if let Some(taken) = taken {
        tx.execute(
            "UPDATE sessions SET title = ?2 WHERE id = ?1",
            params![id, taken],
        )
        .map_err(internal)?;
    }
    let at = match time {
        TitleTime::NowIfTaken(now) => taken.map(|_| now),
        TitleTime::FromRecord(at) => at,
    };
    let timed = match at {
        Some(at) => {
            tx.execute(
                "UPDATE sessions SET updated_at = ?2 WHERE id = ?1 AND updated_at <> ?2",
                params![id, at],
            )
            .map_err(internal)?
                > 0
        }
        None => false,
    };
    let row = find(&tx, id)?.ok_or(SessionError::SessionNotFound)?;
    tx.commit().map_err(internal)?;
    Ok((row, taken.is_some() || timed))
}

/// A session's marks as a write left them (`RETURNING`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Marks {
    /// `done`, `failed` or `None`.
    pub attention: Option<String>,
    pub pinned_at: Option<i64>,
    pub last_sent_at: Option<i64>,
}

/// Runs one `UPDATE … RETURNING attention, pinned_at, last_sent_at`: the marks it left, or
/// `None` when it changed no row.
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

/// A turn ended: `done`, unless the session already has a `failed` not seen. The `attention`
/// it had before (read in the same transaction: `RETURNING` gives only the new one) and the
/// marks it left. `None`: no such session.
pub(super) fn mark_done(
    conn: &mut Connection,
    id: &str,
) -> Result<Option<(Option<String>, Marks)>, SessionError> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(internal)?;
    let before: Option<Option<String>> = tx
        .query_row("SELECT attention FROM sessions WHERE id = ?1", [id], |r| {
            r.get(0)
        })
        .optional()
        .map_err(internal)?;
    let Some(before) = before else {
        return Ok(None);
    };
    let marks = write_marks(
        &tx,
        "UPDATE sessions
         SET attention = CASE WHEN attention = 'failed' THEN 'failed' ELSE 'done' END
         WHERE id = ?1 RETURNING attention, pinned_at, last_sent_at",
        [id],
    )?;
    tx.commit().map_err(internal)?;
    Ok(marks.map(|marks| (before, marks)))
}

/// A turn ended with an error, or the CLI ended by itself with a reason. `None`: no such
/// session.
pub(super) fn mark_failed(conn: &Connection, id: &str) -> Result<Option<Marks>, SessionError> {
    write_marks(
        conn,
        "UPDATE sessions SET attention = 'failed'
         WHERE id = ?1 RETURNING attention, pinned_at, last_sent_at",
        [id],
    )
}

/// A prompt typed in the Hub reached the agent at `now`. `None`: no such session.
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
pub(super) fn pin(conn: &Connection, id: &str, now: i64) -> Result<Option<Marks>, SessionError> {
    write_marks(
        conn,
        "UPDATE sessions SET pinned_at = COALESCE(pinned_at, ?2)
         WHERE id = ?1 AND pinned_at IS NULL RETURNING attention, pinned_at, last_sent_at",
        params![id, now],
    )
}

/// Unpins the session. `None`: no such session, or it was not pinned.
pub(super) fn unpin(conn: &Connection, id: &str) -> Result<Option<Marks>, SessionError> {
    write_marks(
        conn,
        "UPDATE sessions SET pinned_at = NULL
         WHERE id = ?1 AND pinned_at IS NOT NULL RETURNING attention, pinned_at, last_sent_at",
        [id],
    )
}

/// The result was seen. `None`: no such session, or it had nothing to see.
pub(super) fn clear_attention(conn: &Connection, id: &str) -> Result<Option<Marks>, SessionError> {
    write_marks(
        conn,
        "UPDATE sessions SET attention = NULL
         WHERE id = ?1 AND attention IS NOT NULL RETURNING attention, pinned_at, last_sent_at",
        [id],
    )
}

/// Renames a session to `name` (normalized), as the user's name, at `now`. Nothing is written
/// when the stored title, normalized, is that name already. Returns the row as it is now and
/// whether it was written.
pub(super) fn rename(
    conn: &mut Connection,
    id: &str,
    name: &str,
    now: i64,
) -> Result<(Row, bool), SessionError> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(internal)?;
    let row = find(&tx, id)?.ok_or(SessionError::SessionNotFound)?;
    if normalize(&row.title) == name {
        return Ok((row, false));
    }
    tx.execute(
        "UPDATE sessions SET title = ?2, title_by_user = 1, updated_at = ?3 WHERE id = ?1",
        params![id, name, now],
    )
    .map_err(internal)?;
    let row = find(&tx, id)?.ok_or(SessionError::SessionNotFound)?;
    tx.commit().map_err(internal)?;
    Ok((row, true))
}
