use std::sync::{Mutex, PoisonError};
use std::time::Instant;

use hub_agent_base::session::Mail;
use hub_base::stop::StopReason;
use hub_base::store::BUSY_TIMEOUT;
use rusqlite::{Connection, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use super::{Returning, Settings, Unfinished};
use crate::sessions::Queued;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WriteState {
    Open,
    Committed,
    GivenUp,
}

pub(super) struct Row {
    session_id: String,
    event: StopReason,
    from_version: String,
    written_at: i64,
    unfinished: Unfinished,
    settings: Settings,
    unread: String,
    launch: Option<String>,
    tools: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Unread {
    text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pictures: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mail: Option<Mail>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    command: Option<UnreadCommand>,
}

#[derive(Serialize, Deserialize)]
struct UnreadCommand {
    name: String,
    args: Option<String>,
}

impl From<&Queued> for Unread {
    fn from(queued: &Queued) -> Unread {
        Unread {
            text: queued.text.clone(),
            pictures: queued.pictures.clone(),
            mail: queued.mail.clone(),
            command: queued.command.as_ref().map(|command| UnreadCommand {
                name: command.name().to_string(),
                args: command.args().map(str::to_string),
            }),
        }
    }
}

impl Row {
    pub(super) fn new(
        session_id: String,
        event: StopReason,
        written_at: i64,
        returning: &Returning,
    ) -> Row {
        let unread: Vec<Unread> = returning.queue.iter().map(Unread::from).collect();
        Row {
            session_id,
            event,
            from_version: returning.from_version.clone(),
            written_at,
            unfinished: returning.unfinished,
            settings: returning.settings.clone(),
            unread: serde_json::to_string(&unread).unwrap_or_default(),
            launch: returning
                .owner
                .launch()
                .map(|launch| launch.as_str().to_string()),
            tools: returning.owner.tools().map(str::to_string),
        }
    }
}

pub(super) fn write(
    conn: &mut Connection,
    rows: &[Row],
    deadline: Instant,
    state: &Mutex<WriteState>,
) -> rusqlite::Result<()> {
    conn.busy_timeout(deadline.saturating_duration_since(Instant::now()))?;
    let written = write_unless_given_up(conn, rows, state);
    conn.busy_timeout(BUSY_TIMEOUT)?;
    written
}

fn write_unless_given_up(
    conn: &mut Connection,
    rows: &[Row],
    state: &Mutex<WriteState>,
) -> rusqlite::Result<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    for row in rows {
        tx.execute(
            "INSERT OR REPLACE INTO session_returns
                (session_id, event, from_version, written_at, go_on, schedules, unanswered,
                 unread, mode, model, effort, launch, tools)
             SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13
             WHERE EXISTS (SELECT 1 FROM sessions WHERE id = ?1)",
            params![
                row.session_id,
                row.event.as_str(),
                row.from_version,
                row.written_at,
                row.unfinished.go_on,
                row.unfinished.schedules,
                row.unfinished.unanswered,
                row.unread,
                row.settings.mode,
                row.settings.model,
                row.settings.effort,
                row.launch,
                row.tools,
            ],
        )?;
    }
    let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
    if *state == WriteState::Open {
        tx.commit()?;
        *state = WriteState::Committed;
    }
    Ok(())
}
