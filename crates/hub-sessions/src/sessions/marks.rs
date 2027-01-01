use rusqlite::Connection;
use serde_json::{Value, json};

use super::db::{self, Marks};
use super::notices::Why;
use super::{NoticeKind, SessionError, SessionView, Sessions};

#[derive(Debug, Clone, Copy)]
enum Mark {
    Attention,
    PinnedAt,
    LastSentAt,
    AutoCompact,
}

impl Mark {
    fn patch(self, marks: &Marks) -> Value {
        match self {
            Mark::Attention => json!({ "attention": marks.attention }),
            Mark::PinnedAt => json!({ "pinnedAt": marks.pinned_at }),
            Mark::LastSentAt => json!({ "lastSentAt": marks.last_sent_at }),
            Mark::AutoCompact => json!({ "autoCompact": marks.auto_compact }),
        }
    }
}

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
    async fn write_mark_and<T, F>(&self, id: &str, mark: Mark, write: F) -> Result<T, SessionError>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> Result<(Option<Marks>, T), SessionError> + Send + 'static,
    {
        let _held = self.marks.lock().await;
        let (written, other) = self.with_db(move |conn| write(conn)).await?;
        if let Some(marks) = written {
            self.publish("session.patch", Some(id), mark.patch(&marks));
        }
        Ok(other)
    }

    async fn write_mark<F>(&self, id: &str, mark: Mark, write: F) -> Result<(), SessionError>
    where
        F: FnOnce(&Connection) -> Result<Option<Marks>, SessionError> + Send + 'static,
    {
        self.write_mark_and(id, mark, move |conn| Ok((write(conn)?, ())))
            .await
    }

    async fn actor_mark<T, F>(&self, id: &str, mark: Mark, write: F) -> T
    where
        T: Default + Send + 'static,
        F: FnOnce(&mut Connection) -> Result<(Option<Marks>, T), SessionError> + Send + 'static,
    {
        match self.write_mark_and(id, mark, write).await {
            Ok(other) => other,
            Err(e) => {
                self.log.error(&format!("Couldn't mark session {id}: {e}"));
                T::default()
            }
        }
    }

    pub(super) async fn attention_done(&self, id: &str, by_user: bool) {
        let key = id.to_string();
        let again = self
            .actor_mark(id, Mark::Attention, move |conn| {
                Ok(match db::mark_done(conn, &key)? {
                    Some((before, marks)) => (Some(marks), Some(before.is_some())),
                    None => (None, None),
                })
            })
            .await;
        if let Some(again) = again {
            let why = Why {
                by_user,
                again,
                ..Why::default()
            };
            self.notify(id, NoticeKind::Done, why);
        }
    }

    pub(super) async fn attention_failed(&self, id: &str, why: Why) {
        let key = id.to_string();
        let notify = self
            .actor_mark(id, Mark::Attention, move |conn| {
                let written = db::mark_failed(conn, &key)?;
                let found = written.is_some();
                Ok((written, found))
            })
            .await;
        if notify {
            self.notify(id, NoticeKind::Failed, why);
        }
    }

    pub(super) async fn sent(&self, id: &str) {
        let (key, now) = (id.to_string(), self.clock.now());
        self.actor_mark(id, Mark::LastSentAt, move |conn| {
            Ok((db::note_sent(conn, &key, now)?, ()))
        })
        .await;
    }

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
        self.stored_view(id).await
    }

    pub async fn set_auto_compact(
        &self,
        id: &str,
        threshold: Option<u8>,
    ) -> Result<SessionView, SessionError> {
        let key = id.to_string();
        self.write_mark(id, Mark::AutoCompact, move |conn| {
            let written = db::set_auto_compact(conn, &key, threshold)?;
            changed_or_found(conn, &key, written)
        })
        .await?;
        self.stored_view(id).await
    }

    async fn stored_view(&self, id: &str) -> Result<SessionView, SessionError> {
        let key = id.to_string();
        let row = self
            .with_db(move |conn| db::find(conn, &key))
            .await?
            .ok_or(SessionError::SessionNotFound)?;
        self.view(row).await
    }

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
