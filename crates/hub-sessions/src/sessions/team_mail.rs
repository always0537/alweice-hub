use std::collections::BTreeMap;

use hub_agent_base::session::{Mail, MailKind, ReportState};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use serde_json::json;

use super::actor::{Command, Message};
use super::db::{self, Row, internal};
use super::{Caller, Launch, SessionError, Sessions};

pub struct TeamMail {
    pub id: String,
    pub mail: Mail,
    pub wake: bool,
    pub start: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MailEnd {
    Done,
    Stopped,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum KeptWhy {
    Ended,
    Quota,
    Stopped,
    Later,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum MailState {
    Waiting,
    Read,
    Over { end: MailEnd },
    Dropped,
    Kept { why: KeptWhy },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MailStatus {
    pub id: String,
    #[serde(flatten)]
    pub state: MailState,
}

pub type TeamDelivered = (Result<MailStatus, SessionError>, Option<Launch>);

#[derive(Debug, Clone, Copy)]
pub(super) struct Followed {
    state: Option<MailState>,
    with_agent: bool,
}

impl Followed {
    const HANDED_OVER: Followed = Followed {
        state: None,
        with_agent: true,
    };

    fn state(self) -> MailState {
        self.state.unwrap_or(MailState::Waiting)
    }
}

pub(super) fn is_request(mail: &Mail) -> bool {
    let state = mail.report.as_ref().map(|report| &report.state);
    matches!(
        state,
        Some(ReportState::Asks { .. } | ReportState::Reminder { .. })
    )
}

fn tells_of_a_stop(mail: &Mail) -> bool {
    let state = mail.report.as_ref().map(|report| &report.state);
    matches!(
        state,
        Some(ReportState::Done | ReportState::Failed | ReportState::Stopped | ReportState::Ended)
    )
}

fn is_blank(mail: &Mail) -> bool {
    mail.kind != Some(MailKind::Report) && mail.text.trim().is_empty()
}

fn store(
    conn: &Connection,
    session: &str,
    id: &str,
    mail: &Mail,
    with_agent: &[String],
) -> Result<bool, SessionError> {
    let sender = &mail.from.session;
    let json = serde_json::to_string(mail).map_err(internal)?;
    let is_new = conn
        .execute(
            "INSERT INTO team_mail (id, session, sender, mail) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (id) DO NOTHING",
            params![id, session, sender, json],
        )
        .map_err(internal)?
        > 0;
    if is_new && tells_of_a_stop(mail) {
        let older = stored(conn, session)?.into_iter().filter(|(other, mail)| {
            other != id
                && mail.from.session == *sender
                && tells_of_a_stop(mail)
                && !with_agent.contains(other)
        });
        delete(conn, &older.map(|(other, _)| other).collect::<Vec<_>>())?;
    }
    Ok(is_new)
}

fn stored(conn: &Connection, session: &str) -> Result<Vec<(String, Mail)>, SessionError> {
    let mut stmt = conn
        .prepare("SELECT id, mail FROM team_mail WHERE session = ?1 ORDER BY seq")
        .map_err(internal)?;
    let rows = stmt
        .query_map([session], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(internal)?
        .collect::<rusqlite::Result<Vec<(String, String)>>>()
        .map_err(internal)?;
    rows.into_iter()
        .map(|(id, mail)| Ok((id, serde_json::from_str(&mail).map_err(internal)?)))
        .collect()
}

fn delete(conn: &Connection, ids: &[String]) -> Result<(), SessionError> {
    for id in ids {
        conn.execute("DELETE FROM team_mail WHERE id = ?1", [id])
            .map_err(internal)?;
    }
    Ok(())
}

fn delete_requests(conn: &Connection) -> Result<(), SessionError> {
    conn.execute(
        "DELETE FROM team_mail WHERE json_extract(mail, '$.report.state') IN ('asks', 'reminder')",
        [],
    )
    .map_err(internal)?;
    Ok(())
}

fn agent_of(conn: &Connection, session: &str) -> Result<String, SessionError> {
    conn.query_row(
        "SELECT agent_id FROM sessions WHERE id = ?1",
        [session],
        |r| r.get(0),
    )
    .optional()
    .map_err(internal)?
    .ok_or(SessionError::SessionNotFound)
}

pub(super) type Unread = BTreeMap<String, i64>;

impl Sessions {
    pub(crate) async fn forget_requests_cut_off(&self) {
        if let Err(e) = self.with_db(|conn| delete_requests(conn)).await {
            self.log.error(&format!(
                "Couldn't take the requests out of the mail of the teams: {e}"
            ));
        }
    }

    pub async fn team_mail(&self, session: &str, sent: TeamMail, caller: Caller) -> TeamDelivered {
        let (this, session) = (self.clone(), session.to_string());
        let task = tokio::spawn(async move {
            let mut launch = None;
            let result = this
                .team_mail_now(&session, sent, caller, &mut launch)
                .await;
            (result, launch)
        });
        task.await.unwrap_or_else(|e| (Err(db::internal(e)), None))
    }

    async fn team_mail_now(
        &self,
        session: &str,
        sent: TeamMail,
        caller: Caller,
        launch: &mut Option<Launch>,
    ) -> Result<MailStatus, SessionError> {
        let TeamMail {
            id,
            mail,
            wake,
            start,
        } = sent;
        let key = session.to_string();
        let agent_id = self.with_db(move |conn| agent_of(conn, &key)).await?;
        if is_blank(&mail) {
            return Err(SessionError::EmptyPrompt);
        }
        let status = |state| MailStatus {
            id: id.clone(),
            state,
        };
        if let Some(state) = self.mail_state(session, &id)
            && state != MailState::Dropped
        {
            return Ok(status(state));
        }
        if start {
            self.ready_for(session, caller, launch).await?;
        }
        let kept_for = match self.why_not_running(session, &agent_id).await {
            None if !wake => Some(KeptWhy::Later),
            why => why,
        };
        if let Some(why) = kept_for
            && is_request(&mail)
        {
            return Ok(status(MailState::Kept { why }));
        }
        let was_dropped = match self.claim_mail(session, &id) {
            Ok(was_dropped) => was_dropped,
            Err(state) => return Ok(status(state)),
        };
        let is_new = match self.store_mail(session, &id, &mail).await {
            Ok(is_new) => is_new,
            Err(e) => {
                self.unfollow_mail(session, &id);
                return Err(e);
            }
        };
        if !is_new && !was_dropped {
            let why = kept_for.unwrap_or(KeptWhy::Later);
            self.keep_mail(session, &id, false, why).await;
            return Ok(status(MailState::Kept { why }));
        }
        if let Some(why) = kept_for {
            self.keep_mail(session, &id, false, why).await;
            return Ok(status(MailState::Kept { why }));
        }
        let is_request = is_request(&mail);
        let message = Message::of_team(id.clone(), mail);
        let given = self.ask(session, |reply| Command::Prompt { message, reply });
        match given.await {
            Ok(_) => {
                let state = self.mail_state(session, &id);
                Ok(status(state.unwrap_or(MailState::Waiting)))
            }
            Err(SessionError::SessionEnded | SessionError::ShuttingDown) => {
                let why = self.why_ended(&agent_id);
                self.keep_mail(session, &id, is_request, why).await;
                Ok(status(MailState::Kept { why }))
            }
            Err(e) => {
                self.unfollow_mail(session, &id);
                self.delete_mail(session, vec![id.clone()]).await;
                Err(e)
            }
        }
    }

    pub(super) fn why_ended(&self, agent_id: &str) -> KeptWhy {
        match self.quotas.paused(agent_id) {
            Some(_) => KeptWhy::Quota,
            None => KeptWhy::Ended,
        }
    }

    async fn why_not_running(&self, session: &str, agent_id: &str) -> Option<KeptWhy> {
        let handle = self.settle(session).await;
        let runs = handle.is_some_and(|handle| !handle.ending);
        match self.why_ended(agent_id) {
            KeptWhy::Ended if runs => None,
            why => Some(why),
        }
    }

    pub(super) fn follow_mail(&self, session: &str, id: &str, state: MailState, with_agent: bool) {
        let mut live = self.live();
        let mails = live.mails.entry(session.to_string()).or_default();
        let followed = Followed {
            state: Some(state),
            with_agent,
        };
        let before = mails.insert(id.to_string(), followed);
        if before.and_then(|before| before.state) != Some(state) {
            let status = MailStatus {
                id: id.to_string(),
                state,
            };
            self.publish("session.team_mail", Some(session), json!(status));
        }
    }

    fn unfollow_mail(&self, session: &str, id: &str) {
        if let Some(mails) = self.live().mails.get_mut(session) {
            mails.remove(id);
        }
    }

    fn mail_state(&self, session: &str, id: &str) -> Option<MailState> {
        let live = self.live();
        let followed = live.mails.get(session)?.get(id)?;
        Some(followed.state())
    }

    fn claim_mail(&self, session: &str, id: &str) -> Result<bool, MailState> {
        let mut live = self.live();
        let mails = live.mails.entry(session.to_string()).or_default();
        let before = mails.get(id).map(|followed| followed.state());
        match before {
            None | Some(MailState::Dropped) => {
                mails.insert(id.to_string(), Followed::HANDED_OVER);
                Ok(before.is_some())
            }
            Some(state) => Err(state),
        }
    }

    pub(super) async fn take_kept_mail(&self, session: &str) -> Vec<(String, Mail)> {
        let key = session.to_string();
        let kept = match self.with_db(move |conn| stored(conn, &key)).await {
            Ok(stored) => stored,
            Err(e) => {
                self.log.error(&format!(
                    "Couldn't read the mail kept for session {session}: {e}"
                ));
                return Vec::new();
            }
        };
        if kept.is_empty() {
            return kept;
        }
        let mut live = self.live();
        let mails = live.mails.entry(session.to_string()).or_default();
        let with_agent = |id: &String| mails.get(id).is_some_and(|followed| followed.with_agent);
        let kept: Vec<_> = kept.into_iter().filter(|(id, _)| !with_agent(id)).collect();
        for (id, _) in &kept {
            mails
                .entry(id.clone())
                .and_modify(|followed| followed.with_agent = true)
                .or_insert(Followed::HANDED_OVER);
        }
        kept
    }

    pub(super) fn close_mail_left_with_agent(&self, session: &str, why: KeptWhy) {
        let later = Some(MailState::Kept {
            why: KeptWhy::Later,
        });
        let left: Vec<String> = {
            let live = self.live();
            let mails = live.mails.get(session).into_iter().flatten();
            mails
                .filter(|(_, followed)| followed.with_agent && followed.state == later)
                .map(|(id, _)| id.clone())
                .collect()
        };
        for id in left {
            self.follow_mail(session, &id, MailState::Kept { why }, true);
        }
    }

    pub(super) fn mail_with_agent(&self, session: &str) -> Vec<String> {
        let live = self.live();
        let mails = live.mails.get(session).into_iter().flatten();
        mails
            .filter(|(_, followed)| followed.with_agent)
            .map(|(id, _)| id.clone())
            .collect()
    }

    pub(super) async fn keep_mail(&self, session: &str, id: &str, is_request: bool, why: KeptWhy) {
        self.follow_mail(session, id, MailState::Kept { why }, false);
        if is_request {
            self.delete_mail(session, vec![id.to_string()]).await;
            self.unfollow_mail(session, id);
        }
    }

    async fn store_mail(&self, session: &str, id: &str, mail: &Mail) -> Result<bool, SessionError> {
        let (id, mail) = (id.to_string(), mail.clone());
        let with_agent = self.mail_with_agent(session);
        self.write_mail(session, move |conn, session| {
            store(conn, session, &id, &mail, &with_agent)
        })
        .await
    }

    pub(super) async fn delete_mail(&self, session: &str, ids: Vec<String>) {
        let deleted = self.write_mail(session, move |conn, _| delete(conn, &ids));
        if let Err(e) = deleted.await {
            self.log.error(&format!(
                "Couldn't take the mail session {session} no longer needs out: {e}"
            ));
        }
    }

    async fn write_mail<T, F>(&self, session: &str, write: F) -> Result<T, SessionError>
    where
        T: Send + 'static,
        F: FnOnce(&Connection, &str) -> Result<T, SessionError> + Send + 'static,
    {
        let patch = |row: &Row| json!({ "unread": row.unread });
        let held = self.marks.lock().await;
        let (_, _, written) = self.write_row(&held, session, patch, write).await?;
        Ok(written)
    }
}

#[cfg(test)]
mod tests;
