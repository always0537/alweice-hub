use std::collections::HashMap;
use std::path::Path;
use std::sync::PoisonError;

use hub_agent_base::session::AgentCtx;
use unicode_segmentation::UnicodeSegmentation;

use super::actor::{Command, LiveRename};
use super::{DRIVER_TIMEOUT, SessionError, SessionView, Sessions, TIMEOUT_REASON, db};

pub(super) type WriteBacks = HashMap<String, Option<String>>;

pub(crate) const MAX_GRAPHEMES: usize = 200;

pub(crate) fn normalize(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut chars = name.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' && chars.peek() == Some(&'\n') {
            chars.next();
        }
        // U+2028 and U+2029 are line breaks without being control characters.
        if c.is_control() || c == '\u{2028}' || c == '\u{2029}' {
            out.push(' ');
        } else {
            out.push(c);
        }
    }
    out.trim().to_string()
}

pub(crate) fn graphemes(name: &str) -> usize {
    name.graphemes(true).count()
}

impl Sessions {
    pub async fn rename(&self, id: &str, name: &str) -> Result<SessionView, SessionError> {
        let (key, stored, now) = (id.to_string(), name.to_string(), self.clock.now());
        let (row, written) = self
            .with_db(move |conn| db::rename(conn, &key, &stored, now))
            .await?;
        let mut view = self.view(row).await?;
        if written {
            self.publish_updated(&mut view);
            self.write_back(id, name);
        }
        Ok(view)
    }

    fn write_back(&self, id: &str, name: &str) {
        {
            let mut queue = self
                .write_backs
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if let Some(next) = queue.get_mut(id) {
                *next = Some(name.to_string());
                return;
            }
            queue.insert(id.to_string(), None);
        }
        let (sessions, id, mut name) = (self.clone(), id.to_string(), name.to_string());
        tokio::spawn(async move {
            loop {
                sessions.write_back_once(&id, &name).await;
                let next = {
                    let mut queue = sessions
                        .write_backs
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner);
                    let next = queue.get_mut(&id).and_then(Option::take);
                    if next.is_none() {
                        queue.remove(&id);
                    }
                    next
                };
                match next {
                    Some(newer) => name = newer,
                    None => return,
                }
            }
        });
    }

    /// The log must not hold the name.
    async fn write_back_once(&self, id: &str, name: &str) {
        let key = id.to_string();
        let row = match self.with_db(move |conn| db::find(conn, &key)).await {
            Ok(Some(row)) => row,
            Ok(None) => return,
            Err(e) => {
                self.log.error(&format!(
                    "Couldn't write the new name of session {id} back to its agent: {e}"
                ));
                return;
            }
        };
        let title = name.to_string();
        let asked = self.ask(id, |reply| Command::Rename { title, reply }).await;
        let reason = match asked {
            Ok(LiveRename::Done | LiveRename::NotSupported)
            | Err(SessionError::SessionNotFound) => {
                return;
            }
            Ok(LiveRename::Failed(reason)) => reason,
            Err(SessionError::SessionEnded) => match self.rename_ended(&row, name).await {
                Some(reason) => reason,
                None => return,
            },
            Err(e) => e.to_string(),
        };
        let agent = self
            .kinds
            .find(&row.kind)
            .map_or_else(|| row.kind.clone(), |k| k.kind_name().to_string());
        self.log.error(&format!(
            "Couldn't write the new name of session {id} back to {agent}: {reason}"
        ));
    }

    async fn rename_ended(&self, row: &db::Row, name: &str) -> Option<String> {
        let driver = self.driver(&row.kind)?;
        let env = match self.env() {
            Ok(env) => env,
            Err(e) => return Some(e.to_string()),
        };
        let ctx = AgentCtx {
            env,
            dir: row.dir.as_deref().map(Path::new),
        };
        let written = driver.rename(ctx, &row.agent_session_id, Path::new(&row.cwd), name);
        match tokio::time::timeout(DRIVER_TIMEOUT, written).await {
            Ok(Ok(_)) => None,
            Ok(Err(e)) => Some(e.to_string()),
            Err(_) => Some(TIMEOUT_REASON.to_string()),
        }
    }
}

#[cfg(test)]
pub(super) mod tests;
