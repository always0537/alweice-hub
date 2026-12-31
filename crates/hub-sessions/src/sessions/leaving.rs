use std::collections::HashMap;

use futures_util::future::join_all;
use hub_agent_base::session::{LeftHow, Mail, MailFrom, MailKind, Report, ReportState};
use rusqlite::{Connection, OptionalExtension};
use serde_json::json;

use super::db::{Row, internal};
use super::team_mail::TeamMail;
use super::{Caller, ReportView, SessionError, Sessions};

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Leaving {
    worker: String,
    lead: String,
    title: String,
    agent: String,
}

pub(super) type LastReports = HashMap<String, ReportView>;

pub(super) fn leaving_leads_here(
    conn: &Connection,
    ids: &[String],
) -> Result<Vec<Leaving>, SessionError> {
    let mut leaving = Vec::new();
    for id in ids {
        let found = conn
            .query_row(
                "SELECT w.session, w.lead, s.title, a.name
                 FROM workers w
                 JOIN sessions s ON s.id = w.session
                 JOIN agents a ON a.id = s.agent_id
                 JOIN sessions l ON l.id = w.lead
                 WHERE w.session = ?1",
                [id],
                |r| {
                    Ok(Leaving {
                        worker: r.get(0)?,
                        lead: r.get(1)?,
                        title: r.get(2)?,
                        agent: r.get(3)?,
                    })
                },
            )
            .optional()
            .map_err(internal)?;
        leaving.extend(found.filter(|leaving| !ids.contains(&leaving.lead)));
    }
    Ok(leaving)
}

fn clear_empty_team(conn: &Connection, lead: &str) -> Result<(), SessionError> {
    conn.execute(
        "DELETE FROM teams WHERE lead = ?1
             AND NOT EXISTS (SELECT 1 FROM workers WHERE lead = ?1)
             AND NOT EXISTS (SELECT 1 FROM team_elsewhere WHERE lead = ?1)",
        [lead],
    )
    .map_err(internal)?;
    Ok(())
}

fn workers_of(conn: &Connection, leads: &[String]) -> Result<Vec<String>, SessionError> {
    let mut stmt = conn
        .prepare("SELECT session FROM workers WHERE lead = ?1 ORDER BY session")
        .map_err(internal)?;
    let mut workers = Vec::new();
    for lead in leads {
        let of_lead = stmt.query_map([lead], |r| r.get(0)).map_err(internal)?;
        let of_lead = of_lead.collect::<rusqlite::Result<Vec<String>>>();
        workers.extend(of_lead.map_err(internal)?);
    }
    Ok(workers)
}

impl Leaving {
    fn mail(self, machine: &str, last: ReportView) -> TeamMail {
        let id = format!("{}:removed", self.worker);
        let from = MailFrom {
            session: self.worker,
            title: self.title,
            agent: self.agent,
            machine: machine.to_string(),
        };
        let how = LeftHow::Removed;
        let report = Report {
            state: ReportState::Left { how },
            reason: last.reason,
            background: last.background as usize,
            user_said: last.user_said,
        };
        TeamMail {
            id,
            mail: Mail {
                kind: Some(MailKind::Report),
                report: Some(report),
                ..Mail::new(from, last.reply.unwrap_or_default())
            },
            wake: true,
            start: false,
        }
    }
}

impl Sessions {
    pub(super) async fn last_reports(&self, ids: Vec<String>) -> LastReports {
        let workers = match self
            .with_db(move |conn| leaving_leads_here(conn, &ids))
            .await
        {
            Ok(leaving) => leaving.into_iter().map(|leaving| leaving.worker),
            Err(e) => {
                self.log
                    .error(&format!("Couldn't look for the leads to tell: {e}"));
                return LastReports::new();
            }
        };
        let reports = workers.map(|id| async move {
            let report = self.report(&id).await.unwrap_or_default();
            (id, report)
        });
        join_all(reports).await.into_iter().collect()
    }

    pub(super) fn tell_leads(&self, leaving: Vec<Leaving>, mut last: LastReports) {
        for leaving in leaving {
            let last = last.remove(&leaving.worker).unwrap_or_default();
            let sessions = self.clone();
            tokio::spawn(async move { sessions.tell_lead(leaving, last).await });
        }
    }

    async fn tell_lead(&self, leaving: Leaving, last: ReportView) {
        let lead = leaving.lead.clone();
        let mail = leaving.mail(&self.computer_name, last);
        let cleared = self.clear_team_of(&lead).await;
        let told = self.tell_or_keep(&lead, mail).await;
        for e in [cleared.err(), told.err()].into_iter().flatten() {
            if e != SessionError::SessionNotFound {
                self.log.error(&format!(
                    "Couldn't tell session {lead} that a worker of it was removed: {e}"
                ));
            }
        }
    }

    async fn tell_or_keep(&self, lead: &str, mail: TeamMail) -> Result<(), SessionError> {
        let for_later = TeamMail {
            id: mail.id.clone(),
            mail: mail.mail.clone(),
            wake: false,
            start: false,
        };
        let (told, _) = self.team_mail(lead, mail, Caller::Here).await;
        if told.is_ok() {
            return Ok(());
        }
        let (kept, _) = self.team_mail(lead, for_later, Caller::Here).await;
        kept.map(|_| ())
    }

    pub(super) fn free_workers_of(&self, leads: Vec<String>) {
        let sessions = self.clone();
        tokio::spawn(async move {
            let workers = sessions.with_db(move |conn| workers_of(conn, &leads));
            let freed = match workers.await {
                Ok(workers) => join_all(workers.iter().map(|id| sessions.free(id))).await,
                Err(e) => vec![Err(e)],
            };
            for e in freed.into_iter().filter_map(Result::err) {
                if e != SessionError::SessionNotFound {
                    let what = "Couldn't free a worker whose lead was removed";
                    sessions.log.error(&format!("{what}: {e}"));
                }
            }
        });
    }

    async fn free(&self, worker: &str) -> Result<(), SessionError> {
        if self.owner_elsewhere(worker).await.is_none() {
            self.set_lead(worker, None).await?;
        }
        Ok(())
    }

    async fn clear_team_of(&self, lead: &str) -> Result<(), SessionError> {
        let patch = |row: &Row| json!({ "team": row.team });
        let held = self.marks.lock().await;
        self.write_row(&held, lead, patch, clear_empty_team).await?;
        Ok(())
    }
}
