use std::sync::{Mutex, PoisonError};
use std::time::Instant;

use hub_agent_base::session::command::{self, Runs};
use hub_agent_base::session::{HubCommand, Mail};
use hub_base::stop::StopReason;
use hub_base::store::BUSY_TIMEOUT;
use hub_live::caller::{Launch, Owner};
use rusqlite::{Connection, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use super::{Returning, Settings, Unfinished};
use crate::sessions::Queued;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WriteState {
    Open,
    Committed,
    GivenUp,
}

const RETURN_WITHIN_SECS: i64 = 10 * 60;

pub(super) struct Taken {
    pub id: String,
    pub returning: Returning,
}

pub(super) struct Row {
    session_id: String,
    event: StopReason,
    from_version: String,
    written_at: i64,
    unfinished: Unfinished,
    settings: Settings,
    unsaid: bool,
    extra: Option<i64>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    run: Option<String>,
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
            run: queued.run.clone(),
        }
    }
}

impl Unread {
    fn into_queued(self, number: usize) -> Option<Queued> {
        let command = match self.command {
            Some(command) => Some(command.build()?),
            None => None,
        };
        let by_user = self.mail.is_none() && command.is_none();
        Some(Queued {
            queue_id: format!("p{number}"),
            text: self.text,
            pictures: self.pictures,
            mail: self.mail,
            command,
            deferred: false,
            notes: Vec::new(),
            note_ids: Vec::new(),
            of_team: None,
            run: self.run,
            is_silent: false,
            by_user,
        })
    }
}

impl UnreadCommand {
    fn build(self) -> Option<HubCommand> {
        match command::find(&self.name)?.runs {
            Runs::Agent(build) => Some(build(self.args)),
            Runs::Web => None,
        }
    }
}

impl Row {
    pub(super) fn new(session_id: &str, written_at: i64, returning: &Returning) -> Row {
        Row {
            session_id: session_id.to_string(),
            event: returning.event,
            from_version: returning.from_version.clone(),
            written_at,
            unfinished: returning.unfinished,
            settings: returning.settings.clone(),
            unsaid: returning.unsaid,
            extra: returning.extra,
            unread: unread_of(returning),
            launch: returning
                .owner
                .launch()
                .map(|launch| launch.as_str().to_string()),
            tools: returning.owner.tools().map(str::to_string),
        }
    }
}

pub(super) fn unread_of(returning: &Returning) -> String {
    let unread: Vec<Unread> = returning.messages().map(Unread::from).collect();
    serde_json::to_string(&unread).unwrap_or_default()
}

pub(super) fn rewrite_unread(
    conn: &Connection,
    id: &str,
    unread: &str,
    deadline: Instant,
) -> rusqlite::Result<()> {
    conn.busy_timeout(deadline.saturating_duration_since(Instant::now()))?;
    let written = conn.execute(
        "UPDATE session_returns SET unread = ?2 WHERE session_id = ?1 AND taken = 0",
        params![id, unread],
    );
    conn.busy_timeout(BUSY_TIMEOUT)?;
    written.map(|_| ())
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
                 unread, mode, model, effort, launch, tools, unsaid,
                 extra)
             SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15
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
                row.unsaid,
                row.extra,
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

pub(super) fn take(conn: &mut Connection, now: i64, wanted: bool) -> rusqlite::Result<Vec<Taken>> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if wanted {
        tx.execute(
            "DELETE FROM session_returns WHERE taken = 1 OR stage <> 'return' OR written_at < ?1",
            [now - RETURN_WITHIN_SECS],
        )?;
    } else {
        tx.execute("DELETE FROM session_returns", [])?;
    }
    tx.execute("UPDATE session_returns SET taken = 1", [])?;
    let taken = {
        let mut stmt = tx.prepare(
            "SELECT r.session_id, s.agent_id, r.event, r.from_version, r.go_on, r.schedules,
                    r.unanswered, r.unread, r.mode, r.model, r.effort, r.launch, r.tools, r.unsaid,
                    r.extra
             FROM session_returns r JOIN sessions s ON s.id = r.session_id
             ORDER BY s.updated_at DESC, s.id DESC",
        )?;
        let rows = stmt.query_map([], taken_of)?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    tx.commit()?;
    Ok(taken.into_iter().flatten().collect())
}

fn taken_of(r: &rusqlite::Row) -> rusqlite::Result<Option<Taken>> {
    let (event, unread): (String, String) = (r.get(2)?, r.get(7)?);
    let (Some(event), Ok(unread)) = (
        StopReason::from_word(&event),
        serde_json::from_str::<Vec<Unread>>(&unread),
    ) else {
        return Ok(None);
    };
    let owner = match r.get::<_, Option<String>>(11)? {
        Some(launch) => Owner::Elsewhere {
            launch: Launch::from_header(&launch),
            tools: r.get(12)?,
        },
        None => Owner::Here,
    };
    let numbered = (1..).zip(unread);
    Ok(Some(Taken {
        id: r.get(0)?,
        returning: Returning {
            agent_id: r.get(1)?,
            owner,
            event,
            from_version: r.get(3)?,
            unfinished: Unfinished {
                go_on: r.get(4)?,
                schedules: r.get(5)?,
                unanswered: r.get(6)?,
            },
            settings: Settings {
                mode: r.get(8)?,
                model: r.get(9)?,
                effort: r.get(10)?,
            },
            unsaid: r.get(13)?,
            extra: r.get(14)?,
            unread: numbered
                .filter_map(|(number, unread)| unread.into_queued(number))
                .collect(),
            sent_since: Vec::new(),
            over: watch::Sender::default(),
        },
    }))
}

pub(super) fn hold(conn: &Connection, row: &Row) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO session_returns
            (session_id, event, from_version, written_at, taken, stage, go_on, schedules,
             unanswered, unread, mode, model, effort, launch, tools, unsaid, extra)
         SELECT ?1, ?2, ?3, ?4, 1, 'held', ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15
         WHERE EXISTS (SELECT 1 FROM sessions WHERE id = ?1)
         ON CONFLICT (session_id) DO UPDATE SET stage = 'held', unread = excluded.unread
         WHERE taken = 1",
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
            row.unsaid,
            row.extra,
        ],
    )
    .map(|_| ())
}

pub(super) fn forget(conn: &Connection, id: &str) -> rusqlite::Result<usize> {
    conn.execute(
        "DELETE FROM session_returns WHERE session_id = ?1 AND taken = 1",
        [id],
    )
}
