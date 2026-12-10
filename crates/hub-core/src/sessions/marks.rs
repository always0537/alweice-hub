//! The marks the sidebar shows on a session: a result not seen yet (`attention`), when it was
//! pinned (`pinnedAt`) and when a message typed in the Hub last reached the agent
//! (`lastSentAt`). They live only in the `sessions` table. Each write is one statement, run
//! under one lock with the read back and the `session.patch` that carries the value read back,
//! so of two messages about one mark the later one holds the newer value.

use rusqlite::Connection;
use serde_json::{Value, json};

use super::db::{self, Marks};
use super::{SessionError, SessionView, Sessions};

/// Which mark a write changes: the one key its `session.patch` carries.
#[derive(Debug, Clone, Copy)]
enum Mark {
    Attention,
    PinnedAt,
    LastSentAt,
}

impl Mark {
    fn patch(self, marks: &Marks) -> Value {
        match self {
            Mark::Attention => json!({ "attention": marks.attention }),
            Mark::PinnedAt => json!({ "pinnedAt": marks.pinned_at }),
            Mark::LastSentAt => json!({ "lastSentAt": marks.last_sent_at }),
        }
    }
}

/// `SessionNotFound` when a write that changed nothing was on a session that does not exist.
fn changed_or_found(
    conn: &Connection,
    id: &str,
    written: Option<Marks>,
) -> Result<Option<Marks>, SessionError> {
    if written.is_none() && db::find(conn, id)?.is_none() {
        return Err(SessionError::SessionNotFound);
    }
    Ok(written)
}

impl Sessions {
    /// Under the marks lock: runs `write` and, when it changed the row, sends `session.patch`
    /// with `mark` as `write` read it back.
    async fn write_mark<F>(&self, id: &str, mark: Mark, write: F) -> Result<(), SessionError>
    where
        F: FnOnce(&Connection) -> Result<Option<Marks>, SessionError> + Send + 'static,
    {
        let _held = self.marks.lock().await;
        let written = self.with_db(move |conn| write(conn)).await?;
        if let Some(marks) = written {
            self.publish("session.patch", Some(id), mark.patch(&marks));
        }
        Ok(())
    }

    /// A write of the actor: a failure is logged, the conversation goes on.
    async fn actor_mark<F>(&self, id: &str, mark: Mark, write: F)
    where
        F: FnOnce(&Connection) -> Result<Option<Marks>, SessionError> + Send + 'static,
    {
        if let Err(e) = self.write_mark(id, mark, write).await {
            self.log.error(&format!("Couldn't mark session {id}: {e}"));
        }
    }

    /// A turn ended: `done`, unless the session has a `failed` not seen.
    pub(super) async fn attention_done(&self, id: &str) {
        let key = id.to_string();
        self.actor_mark(id, Mark::Attention, move |conn| db::mark_done(conn, &key))
            .await;
    }

    /// A turn ended with an error, or the CLI ended by itself with a reason.
    pub(super) async fn attention_failed(&self, id: &str) {
        let key = id.to_string();
        self.actor_mark(id, Mark::Attention, move |conn| db::mark_failed(conn, &key))
            .await;
    }

    /// A prompt typed in the Hub reached the agent now.
    pub(super) async fn sent(&self, id: &str) {
        let (key, now) = (id.to_string(), self.clock.now());
        self.actor_mark(id, Mark::LastSentAt, move |conn| {
            db::note_sent(conn, &key, now)
        })
        .await;
    }

    /// Pins the session (now; one pinned already keeps its time) or unpins it, and returns it.
    /// `session.patch` goes out only when that changed something. Ended sessions too: only the
    /// database is touched.
    pub async fn set_pinned(&self, id: &str, pinned: bool) -> Result<SessionView, SessionError> {
        let (key, now) = (id.to_string(), self.clock.now());
        self.write_mark(id, Mark::PinnedAt, move |conn| {
            let written = if pinned {
                db::pin(conn, &key, now)?
            } else {
                db::unpin(conn, &key)?
            };
            changed_or_found(conn, &key, written)
        })
        .await?;
        let key = id.to_string();
        let row = self
            .with_db(move |conn| db::find(conn, &key))
            .await?
            .ok_or(SessionError::SessionNotFound)?;
        self.view(row).await
    }

    /// The session's result was seen: its `attention` is cleared. `session.patch` goes out only
    /// when it had one.
    pub async fn mark_seen(&self, id: &str) -> Result<(), SessionError> {
        let key = id.to_string();
        self.write_mark(id, Mark::Attention, move |conn| {
            let written = db::clear_attention(conn, &key)?;
            changed_or_found(conn, &key, written)
        })
        .await
    }
}

#[cfg(test)]
mod tests;
