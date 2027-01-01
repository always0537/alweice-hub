use hub_agent_base::session::{Mail, MailFrom, MailKind};
use hub_live::caller::{Owner, new_owner};
use hub_live::once::Once;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{MutexGuard, oneshot};
use ulid::Ulid;

use super::actor::{Command, Message};
use super::db::{self, Row, internal};
use super::live::{Entry, Opening, title_of, wait_ended};
use super::{Caller, Launch, SessionError, SessionView, Sessions};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamMember {
    pub session: String,
    pub hub: String,
    pub title: String,
    pub machine: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Team {
    pub hub: String,
    pub held: bool,
    pub elsewhere: Vec<TeamMember>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Reports {
    pub no: i64,
    pub read: i64,
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Now {
    pub running: bool,
    pub background: u32,
}

pub struct NewWorker {
    pub agent_id: String,
    pub cwd: String,
    pub lead: TeamMember,
    pub lead_agent: String,
    pub opened_by: MailFrom,
    pub task: String,
    pub title: Option<String>,
    pub model: Option<String>,
}

pub(super) type MarksHeld<'a> = MutexGuard<'a, ()>;

type StartedWorker = Result<(SessionView, Option<Launch>), SessionError>;
pub(super) type WorkersStarted = Once<Ulid, StartedWorker>;

fn forget_who_led(
    conn: &Connection,
    id: &str,
    lead: Option<&TeamMember>,
) -> Result<(), SessionError> {
    conn.execute(
        "DELETE FROM team_mail WHERE session = ?1 AND id GLOB ?1 || ':*:lead:*'
             AND sender IS NOT ?2",
        params![id, lead.map(|lead| &lead.session)],
    )
    .map_err(internal)?;
    Ok(())
}

pub(super) fn set_lead(
    conn: &Connection,
    id: &str,
    lead: Option<&TeamMember>,
    now: Now,
) -> Result<(), SessionError> {
    forget_who_led(conn, id, lead)?;
    let Some(lead) = lead else {
        conn.execute(
            "UPDATE sessions SET last_report_no = w.no + 1
             FROM workers w WHERE w.session = sessions.id AND sessions.id = ?1",
            [id],
        )
        .map_err(internal)?;
        conn.execute("DELETE FROM workers WHERE session = ?1", [id])
            .map_err(internal)?;
        return Ok(());
    };
    let is_worker: bool = conn
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM workers WHERE session = ?1)",
            [&lead.session],
            |r| r.get(0),
        )
        .map_err(internal)?;
    if is_worker || lead.session == id {
        return Err(SessionError::BadLead);
    }
    conn.execute(
        "UPDATE workers SET no = no + 1, read = no + 1, state = NULL, reason = NULL,
             user_said = '[]', background = ?3
         WHERE session = ?1 AND lead <> ?2",
        params![id, lead.session, now.background],
    )
    .map_err(internal)?;
    conn.execute(
        "INSERT INTO workers (session, lead, lead_hub, lead_title, lead_machine, no, read,
             background, running)
         SELECT id, ?2, ?3, ?4, ?5, last_report_no, last_report_no, ?6, ?7
         FROM sessions WHERE id = ?1
         ON CONFLICT (session) DO UPDATE SET lead = excluded.lead, lead_hub = excluded.lead_hub,
             lead_title = excluded.lead_title, lead_machine = excluded.lead_machine",
        params![
            id,
            lead.session,
            lead.hub,
            lead.title,
            lead.machine,
            now.background,
            now.running
        ],
    )
    .map_err(internal)?;
    conn.execute("UPDATE sessions SET pinned_at = NULL WHERE id = ?1", [id])
        .map_err(internal)?;
    Ok(())
}

fn set_team(
    conn: &Connection,
    id: &str,
    team: Option<&Team>,
    was: Option<&str>,
) -> Result<(), SessionError> {
    let hub: Option<String> = conn
        .query_row("SELECT hub FROM teams WHERE lead = ?1", [id], |r| r.get(0))
        .optional()
        .map_err(internal)?;
    if hub.as_deref() != was {
        return Err(SessionError::TeamTaken);
    }
    for table in ["teams", "team_elsewhere"] {
        conn.execute(&format!("DELETE FROM {table} WHERE lead = ?1"), [id])
            .map_err(internal)?;
    }
    let Some(team) = team else {
        return Ok(());
    };
    conn.execute(
        "INSERT INTO teams (lead, hub, held) VALUES (?1, ?2, ?3)",
        params![id, team.hub, team.held],
    )
    .map_err(internal)?;
    for worker in &team.elsewhere {
        conn.execute(
            "INSERT OR REPLACE INTO team_elsewhere (lead, worker, hub, title, machine)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, worker.session, worker.hub, worker.title, worker.machine],
        )
        .map_err(internal)?;
    }
    Ok(())
}

pub(super) fn delete_rows(conn: &Connection, id: &str) -> Result<(), SessionError> {
    for (table, column) in [
        ("workers", "session"),
        ("teams", "lead"),
        ("team_elsewhere", "lead"),
        ("team_mail", "session"),
    ] {
        conn.execute(&format!("DELETE FROM {table} WHERE {column} = ?1"), [id])
            .map_err(internal)?;
    }
    Ok(())
}

impl Sessions {
    pub async fn start_worker(
        &self,
        request: Ulid,
        worker: NewWorker,
        caller: Caller,
    ) -> StartedWorker {
        let this = self.clone();
        let start = || async move {
            let owner = new_owner(&caller);
            let launch = owner.launch();
            let view = this.start_with_task(worker, owner).await?;
            Ok((view, launch))
        };
        let started = self.workers_started.once(request, start).await;
        started.unwrap_or_else(|| Err(internal("starting a worker failed")))
    }

    async fn start_with_task(
        &self,
        worker: NewWorker,
        owner: Owner,
    ) -> Result<SessionView, SessionError> {
        if worker.task.trim().is_empty() {
            return Err(SessionError::EmptyPrompt);
        }
        let task = Mail {
            kind: Some(MailKind::Task),
            lead: Some(MailFrom {
                session: worker.lead.session.clone(),
                title: worker.lead.title.clone(),
                agent: worker.lead_agent,
                machine: worker.lead.machine.clone(),
            }),
            ..Mail::new(worker.opened_by, worker.task)
        };
        let opening = Opening {
            id: Ulid::new().to_string(),
            agent_id: &worker.agent_id,
            cwd: &worker.cwd,
            title_by_user: worker.title.is_some(),
            title: worker.title.unwrap_or_else(|| title_of(&task.text)),
            lead: Some(worker.lead),
            schedule: None,
            has_prompt: true,
        };
        self.open_to_work(opening, worker.model, Message::mail(task), owner)
            .await
    }

    pub(super) async fn open_to_work(
        &self,
        opening: Opening<'_>,
        model: Option<String>,
        work: Message,
        owner: Owner,
    ) -> Result<SessionView, SessionError> {
        let id = opening.id.clone();
        let opened = self.open_and_give(opening, model, work, owner).await;
        if opened.is_err() {
            self.remove_failed(&id).await;
        }
        opened
    }

    async fn open_and_give(
        &self,
        opening: Opening<'_>,
        model: Option<String>,
        work: Message,
        owner: Owner,
    ) -> Result<SessionView, SessionError> {
        let (view, _) = self.open_new(opening, owner).await?;
        if let Some(id_or_name) = model {
            self.ask(&view.id, |reply| Command::PickModel { id_or_name, reply })
                .await?;
        }
        self.give_message(&view.id, work).await?;
        Ok(view)
    }

    async fn remove_failed(&self, id: &str) {
        match self.delete_untold(id).await {
            Ok(_) | Err(SessionError::SessionNotFound) => {}
            Err(e) => self.log.error(&format!(
                "Couldn't remove session {id}, which failed to start: {e}"
            )),
        }
    }

    pub async fn set_lead(
        &self,
        id: &str,
        lead: Option<TeamMember>,
    ) -> Result<SessionView, SessionError> {
        loop {
            if let Some(handle) = self.settle(id).await {
                let (reply, answer) = oneshot::channel();
                let command = Command::SetLead {
                    lead: lead.clone(),
                    reply,
                };
                if handle.commands.send(command).is_ok()
                    && let Ok(answer) = answer.await
                {
                    return answer;
                }
                wait_ended(handle).await;
                continue;
            }
            let held = self.marks.lock().await;
            if let Some(Entry::Running(_)) = self.live().entries.get(id) {
                continue;
            }
            let (_, row, ()) = self.write_lead(&held, id, lead, Now::default()).await?;
            drop(held);
            return self.view(row).await;
        }
    }

    pub(super) async fn write_lead(
        &self,
        held: &MarksHeld<'_>,
        id: &str,
        lead: Option<TeamMember>,
        now: Now,
    ) -> Result<(Row, Row, ()), SessionError> {
        let patch = |row: &Row| {
            json!({
                "lead": row.lead,
                "report": row.report,
                "pinnedAt": row.pinned_at,
            })
        };
        let write = move |conn: &Connection, id: &str| set_lead(conn, id, lead.as_ref(), now);
        let (before, row, ()) = self.write_row(held, id, patch, write).await?;
        if before.unread != row.unread {
            let unread = json!({ "unread": row.unread });
            self.publish("session.patch", Some(id), unread);
        }
        Ok((before, row, ()))
    }

    pub async fn set_team(
        &self,
        id: &str,
        team: Option<Team>,
        was: Option<String>,
    ) -> Result<SessionView, SessionError> {
        let patch = |row: &Row| json!({ "team": row.team });
        let held = self.marks.lock().await;
        let (_, row, ()) = self
            .write_row(&held, id, patch, move |conn, id| {
                set_team(conn, id, team.as_ref(), was.as_deref())
            })
            .await?;
        drop(held);
        self.view(row).await
    }

    pub(super) async fn write_row<T, F>(
        &self,
        _held: &MarksHeld<'_>,
        id: &str,
        patch: fn(&Row) -> Value,
        write: F,
    ) -> Result<(Row, Row, T), SessionError>
    where
        T: Send + 'static,
        F: FnOnce(&Connection, &str) -> Result<T, SessionError> + Send + 'static,
    {
        let key = id.to_string();
        let (before, row, written) = self
            .with_db(move |conn| {
                let tx = conn
                    .transaction_with_behavior(TransactionBehavior::Immediate)
                    .map_err(internal)?;
                let before = db::find(&tx, &key)?.ok_or(SessionError::SessionNotFound)?;
                let written = write(&tx, &key)?;
                let row = db::find(&tx, &key)?.ok_or(SessionError::SessionNotFound)?;
                tx.commit().map_err(internal)?;
                Ok((before, row, written))
            })
            .await?;
        let now = patch(&row);
        if now != patch(&before) {
            self.publish("session.patch", Some(id), now);
        }
        Ok((before, row, written))
    }
}

#[cfg(test)]
mod tests;
