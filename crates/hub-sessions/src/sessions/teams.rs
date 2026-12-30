use hub_agent_base::session::{Mail, MailFrom, MailKind};
use hub_base::caller::{Owner, new_owner};
use hub_base::once::Once;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use ulid::Ulid;

use super::actor::Command;
use super::db::{self, Row, internal};
use super::live::{Opening, title_of};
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

type StartedWorker = Result<(SessionView, Option<Launch>), SessionError>;
pub(super) type WorkersStarted = Once<Ulid, StartedWorker>;

pub(super) fn set_lead(
    conn: &Connection,
    id: &str,
    lead: Option<&TeamMember>,
) -> Result<(), SessionError> {
    let Some(lead) = lead else {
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
        "INSERT INTO workers (session, lead, lead_hub, lead_title, lead_machine)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (session) DO UPDATE SET lead = excluded.lead, lead_hub = excluded.lead_hub,
             lead_title = excluded.lead_title, lead_machine = excluded.lead_machine",
        params![id, lead.session, lead.hub, lead.title, lead.machine],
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
            let id = Ulid::new().to_string();
            match this.start_with_task(&id, worker, owner).await {
                Ok(view) => Ok((view, launch)),
                Err(e) => {
                    this.remove_failed_worker(&id).await;
                    Err(e)
                }
            }
        };
        let started = self.workers_started.once(request, start).await;
        started.unwrap_or_else(|| Err(internal("starting a worker failed")))
    }

    async fn start_with_task(
        &self,
        id: &str,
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
            id: id.to_string(),
            agent_id: &worker.agent_id,
            cwd: &worker.cwd,
            title_by_user: worker.title.is_some(),
            title: worker.title.unwrap_or_else(|| title_of(&task.text)),
            lead: Some(worker.lead),
            has_prompt: true,
        };
        let (view, _) = self.open_new(opening, owner).await?;
        if let Some(id_or_name) = worker.model {
            self.ask(id, |reply| Command::PickModel { id_or_name, reply })
                .await?;
        }
        self.prompt_mail(id, task).await?;
        Ok(view)
    }

    async fn remove_failed_worker(&self, id: &str) {
        match self.delete(id).await {
            Ok(()) | Err(SessionError::SessionNotFound) => {}
            Err(e) => self.log.error(&format!(
                "Couldn't remove worker {id}, which failed to start: {e}"
            )),
        }
    }

    pub async fn set_lead(
        &self,
        id: &str,
        lead: Option<TeamMember>,
    ) -> Result<SessionView, SessionError> {
        let patch = |row: &Row| {
            json!({
                "lead": row.lead,
                "report": row.report,
                "pinnedAt": row.pinned_at,
            })
        };
        self.write_team(id, patch, move |conn, id| set_lead(conn, id, lead.as_ref()))
            .await
    }

    pub async fn set_team(
        &self,
        id: &str,
        team: Option<Team>,
        was: Option<String>,
    ) -> Result<SessionView, SessionError> {
        let patch = |row: &Row| json!({ "team": row.team });
        self.write_team(id, patch, move |conn, id| {
            set_team(conn, id, team.as_ref(), was.as_deref())
        })
        .await
    }

    async fn write_team<F>(
        &self,
        id: &str,
        patch: fn(&Row) -> Value,
        write: F,
    ) -> Result<SessionView, SessionError>
    where
        F: FnOnce(&Connection, &str) -> Result<(), SessionError> + Send + 'static,
    {
        let key = id.to_string();
        let row = {
            let _held = self.marks.lock().await;
            let (before, row) = self
                .with_db(move |conn| {
                    let tx = conn
                        .transaction_with_behavior(TransactionBehavior::Immediate)
                        .map_err(internal)?;
                    let before = db::find(&tx, &key)?.ok_or(SessionError::SessionNotFound)?;
                    write(&tx, &key)?;
                    let row = db::find(&tx, &key)?.ok_or(SessionError::SessionNotFound)?;
                    tx.commit().map_err(internal)?;
                    Ok((before, row))
                })
                .await?;
            let now = patch(&row);
            if now != patch(&before) {
                self.publish("session.patch", Some(id), now);
            }
            row
        };
        self.view(row).await
    }
}
