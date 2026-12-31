use std::time::Duration;

use hub_agent_base::session::{BackgroundItem, Item, end_of_reply};
use hub_base::paths::MAX_TEXT;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::db::{Row, internal};
use super::teams::Now;
use super::{SessionError, Sessions, db};

#[cfg(test)]
mod tests;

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

#[derive(Serialize, Deserialize)]
struct Said {
    after: i64,
    text: String,
}

fn count(
    conn: &Connection,
    id: &str,
    stopped: &StoppedAs,
    now: Now,
    is_read: bool,
) -> Result<(), SessionError> {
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
    if is_read && let Some(report) = find(conn, id)? {
        mark_read(conn, id, report.no)?;
    }
    Ok(())
}

fn is_running(conn: &Connection, id: &str) -> Result<bool, SessionError> {
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM workers WHERE session = ?1 AND running = 1)",
        [id],
        |r| r.get(0),
    )
    .map_err(internal)
}

fn find(conn: &Connection, id: &str) -> Result<Option<ReportView>, SessionError> {
    conn.query_row(
        "SELECT no, read, state, reason, background, user_said FROM workers WHERE session = ?1",
        [id],
        |r| {
            let said: String = r.get(5)?;
            Ok(ReportView {
                user_said: texts(parse_said(&said)),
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

fn parse_said(json: &str) -> Vec<Said> {
    serde_json::from_str(json).unwrap_or_default()
}

fn texts(said: Vec<Said>) -> Vec<String> {
    said.into_iter().map(|said| said.text).collect()
}

fn change_said(
    conn: &Connection,
    id: &str,
    change: impl FnOnce(i64, &mut Vec<Said>),
) -> Result<(), SessionError> {
    let found: Option<(i64, String)> = conn
        .query_row(
            "SELECT no, user_said FROM workers WHERE session = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(internal)?;
    let Some((no, said)) = found else {
        return Ok(());
    };
    let mut said = parse_said(&said);
    change(no, &mut said);
    let said = serde_json::to_string(&said).map_err(internal)?;
    conn.execute(
        "UPDATE workers SET user_said = ?2 WHERE session = ?1",
        params![id, said],
    )
    .map_err(internal)?;
    Ok(())
}

fn keep_newest(said: &mut Vec<Said>, limit: usize) {
    let mut size: usize = said.iter().map(|said| said.text.len()).sum();
    let dropped = said
        .iter()
        .take_while(|said| {
            let over = size > limit;
            if over {
                size -= said.text.len();
            }
            over
        })
        .count();
    said.drain(..dropped);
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
    change_said(conn, id, |_, said| said.retain(|said| said.after >= no))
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
        let returning: Vec<String> = self.live().returning.keys().cloned().collect();
        let returning = json!(returning).to_string();
        let counted = self
            .with_db(move |conn| {
                conn.execute(
                    "UPDATE workers SET no = no + 1, state = ?1, reason = NULL, background = 0,
                         running = 0
                     WHERE running = 1 AND session NOT IN (SELECT value FROM json_each(?2))",
                    [StoppedAs::Ended.state(), &returning],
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

    pub(super) async fn worker_stopped(
        &self,
        id: &str,
        stopped: StoppedAs,
        now: Now,
        is_read: bool,
    ) {
        let write = move |conn: &Connection, id: &str| count(conn, id, &stopped, now, is_read);
        self.write_stop(id, write).await;
    }

    pub(super) async fn worker_did_not_come_back(&self, id: &str, is_read: bool) {
        let write = move |conn: &Connection, id: &str| {
            if is_running(conn, id)? {
                count(conn, id, &StoppedAs::Ended, Now::default(), is_read)?;
            }
            Ok(())
        };
        self.write_stop(id, write).await;
    }

    async fn write_stop<F>(&self, id: &str, write: F)
    where
        F: FnOnce(&Connection, &str) -> Result<(), SessionError> + Send + 'static,
    {
        if let Err(e) = self.write_report(id, write).await {
            self.log
                .error(&format!("Couldn't count a stop of worker {id}: {e}"));
        }
    }

    pub(super) async fn user_said(&self, id: &str, mut text: String) {
        text.truncate(text.floor_char_boundary(MAX_TEXT));
        let key = id.to_string();
        let written = self
            .with_db(move |conn| {
                change_said(conn, &key, |after, said| {
                    said.push(Said { after, text });
                    keep_newest(said, MAX_TEXT);
                })
            })
            .await;
        if let Err(e) = written {
            self.log.error(&format!(
                "Couldn't keep what the user told worker {id}: {e}"
            ));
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
            background: count_of(&self.state_of(id).background),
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
