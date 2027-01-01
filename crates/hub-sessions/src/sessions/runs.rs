use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::db::internal;
use super::{SessionError, Sessions};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleName {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    Working,
    Done,
    Failed,
    Stopped,
    CutOff,
}

impl RunState {
    fn from_db(value: &str) -> RunState {
        match value {
            "working" => RunState::Working,
            "done" => RunState::Done,
            "stopped" => RunState::Stopped,
            "cut_off" => RunState::CutOff,
            _ => RunState::Failed,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RunView {
    pub id: String,
    pub session: String,
    pub state: RunState,
    pub why: Option<String>,
}

fn view_of(r: &rusqlite::Row) -> rusqlite::Result<RunView> {
    let state: String = r.get(2)?;
    Ok(RunView {
        id: r.get(0)?,
        session: r.get(1)?,
        state: RunState::from_db(&state),
        why: r.get(3)?,
    })
}

fn find(conn: &Connection, id: &str) -> Result<Option<RunView>, SessionError> {
    conn.query_row(
        "SELECT id, session, state, why FROM session_runs WHERE id = ?1",
        [id],
        view_of,
    )
    .optional()
    .map_err(internal)
}

fn delete(conn: &Connection, id: &str) -> Result<bool, SessionError> {
    let deleted = conn
        .execute("DELETE FROM session_runs WHERE id = ?1", [id])
        .map_err(internal)?;
    Ok(deleted > 0)
}

impl Sessions {
    pub async fn run_status(&self, id: &str) -> Result<RunView, SessionError> {
        let key = id.to_string();
        let found = self.with_db(move |conn| find(conn, &key)).await?;
        found.ok_or(SessionError::RunNotFound)
    }

    pub async fn forget_run(&self, id: &str) -> Result<(), SessionError> {
        let key = id.to_string();
        match self.with_db(move |conn| delete(conn, &key)).await? {
            true => Ok(()),
            false => Err(SessionError::RunNotFound),
        }
    }
}

#[cfg(test)]
mod tests;
