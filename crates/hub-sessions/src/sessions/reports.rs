use std::time::Duration;

use hub_agent_base::session::{BackgroundItem, Item, end_of_reply};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use serde_json::json;

use super::db::{Row, internal};
use super::teams::Now;
use super::{SessionError, Sessions, db};

const READ_REPLY_TIMEOUT: Duration = Duration::from_secs(8);

pub(super) const FOR_QUOTA: &str = "quota";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum StoppedAs {
    Done,
    Failed(String),
    Interrupted,
    Ended,
}

impl StoppedAs {
    fn state(&self) -> &'static str {
        match self {
            StoppedAs::Done => "done",
            StoppedAs::Failed(_) => "failed",
            StoppedAs::Interrupted => "stopped",
            StoppedAs::Ended => "ended",
        }
    }

    fn reason(&self) -> Option<&str> {
        match self {
            StoppedAs::Failed(reason) => Some(reason),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportView {
    pub no: i64,
    pub read: i64,
    pub state: Option<String>,
    pub reason: Option<String>,
    pub background: u32,
    pub reply: Option<String>,
    pub user_said: Vec<String>,
}

fn count(conn: &Connection, id: &str, stopped: &StoppedAs, now: Now) -> Result<(), SessionError> {
    conn.execute(
        "UPDATE workers SET no = no + 1, state = ?2, reason = ?3, background = ?4, running = ?5
         WHERE session = ?1",
        params![
            id,
            stopped.state(),
            stopped.reason(),
            now.background,
            now.running
        ],
    )
    .map_err(internal)?;
    Ok(())
}

fn find(conn: &Connection, id: &str) -> Result<Option<ReportView>, SessionError> {
    conn.query_row(
        "SELECT no, read, state, reason, background FROM workers WHERE session = ?1",
        [id],
        |r| {
            Ok(ReportView {
                no: r.get(0)?,
                read: r.get(1)?,
                state: r.get(2)?,
                reason: r.get(3)?,
                background: r.get(4)?,
                ..ReportView::default()
            })
        },
    )
    .optional()
    .map_err(internal)
}

fn mark_read(conn: &Connection, id: &str, no: i64) -> Result<(), SessionError> {
    let last = find(conn, id)?.map_or(0, |report| report.no);
    if no > last {
        return Err(SessionError::NoSuchReport);
    }
    conn.execute(
        "UPDATE workers SET read = ?2 WHERE session = ?1 AND read < ?2",
        params![id, no],
    )
    .map_err(internal)?;
    Ok(())
}

pub(super) fn count_of(background: &[BackgroundItem]) -> u32 {
    background.len().try_into().unwrap_or(u32::MAX)
}

fn last_reply(items: Vec<Item>) -> Option<String> {
    items.into_iter().rev().find_map(|item| match item {
        Item::Assistant { text, .. } => Some(end_of_reply(&text)),
        _ => None,
    })
}

impl Sessions {
    pub(crate) async fn count_cut_off_workers(&self) {
        let counted = self
            .with_db(|conn| {
                conn.execute(
                    "UPDATE workers SET no = no + 1, state = ?1, reason = NULL, background = 0,
                         running = 0
                     WHERE running = 1",
                    [StoppedAs::Ended.state()],
                )
                .map_err(internal)
            })
            .await;
        if let Err(e) = counted {
            self.log
                .error(&format!("Couldn't count the workers cut off: {e}"));
        }
    }

    pub(super) async fn worker_runs(&self, id: &str) -> bool {
        let key = id.to_string();
        let _held = self.marks.lock().await;
        let written = self
            .with_db(move |conn| {
                conn.execute("UPDATE workers SET running = 1 WHERE session = ?1", [key])
                    .map_err(internal)
            })
            .await;
        written.unwrap_or_else(|e| {
            self.log
                .error(&format!("Couldn't note that worker {id} runs: {e}"));
            0
        }) > 0
    }

    pub(super) async fn worker_stopped(&self, id: &str, stopped: StoppedAs, now: Now) {
        let write = move |conn: &Connection, id: &str| count(conn, id, &stopped, now);
        if let Err(e) = self.write_report(id, write).await {
            self.log
                .error(&format!("Couldn't count a stop of worker {id}: {e}"));
        }
    }

    pub async fn read_report(&self, id: &str, no: i64) -> Result<(), SessionError> {
        self.write_report(id, move |conn, id| mark_read(conn, id, no))
            .await
    }

    async fn write_report<F>(&self, id: &str, write: F) -> Result<(), SessionError>
    where
        F: FnOnce(&Connection, &str) -> Result<(), SessionError> + Send + 'static,
    {
        let patch = |row: &Row| json!({ "report": row.report });
        let held = self.marks.lock().await;
        self.write_row(&held, id, patch, write).await?;
        Ok(())
    }

    pub async fn report(&self, id: &str) -> Result<ReportView, SessionError> {
        let key = id.to_string();
        let found = self
            .with_db(move |conn| {
                db::find(conn, &key)?.ok_or(SessionError::SessionNotFound)?;
                find(conn, &key)
            })
            .await?;
        let report = found.unwrap_or_else(|| ReportView {
            background: count_of(&self.state_of(id).2),
            ..ReportView::default()
        });
        Ok(ReportView {
            reply: self.last_reply_of(id).await,
            ..report
        })
    }

    async fn last_reply_of(&self, id: &str) -> Option<String> {
        match tokio::time::timeout(READ_REPLY_TIMEOUT, self.items(id)).await {
            Ok(Ok(view)) => last_reply(view.items),
            Ok(Err(e)) => {
                self.log.error(&format!(
                    "Couldn't read the last reply of session {id}: {e}"
                ));
                None
            }
            Err(_) => None,
        }
    }
}
