use hub_agent_base::session::Mail;
use hub_live::caller::new_owner;
use hub_live::once::Once;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use ulid::Ulid;

use super::actor::Message;
use super::db::internal;
use super::live::Opening;
use super::{Caller, Launch, SessionError, Sessions};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleName {
    pub id: String,
    pub name: String,
    pub run: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RunView {
    pub id: String,
    pub session: String,
}

const KEPT_SECS: i64 = 30 * 24 * 60 * 60;

#[derive(Debug, Clone)]
pub struct RunSchedule {
    pub id: String,
    pub name: String,
    pub machine: String,
}

#[derive(Debug, Clone)]
pub enum RunTo {
    New {
        agent_id: String,
        cwd: String,
        model: Option<String>,
    },
    Session(String),
}

#[derive(Debug, Clone)]
pub struct NewRun {
    pub id: Ulid,
    pub schedule: RunSchedule,
    pub text: String,
    pub to: RunTo,
}

#[derive(Clone)]
pub struct StartedRun {
    pub run: Result<RunView, SessionError>,
    pub session: String,
    pub launch: Option<Launch>,
}

pub(super) type RunsGiven = Once<Ulid, StartedRun>;

struct KeptRun {
    session: String,
    given: bool,
}

fn find(conn: &Connection, id: &str) -> Result<Option<KeptRun>, SessionError> {
    let sql = "SELECT session, given FROM session_runs WHERE id = ?1";
    let read = |r: &rusqlite::Row| {
        Ok(KeptRun {
            session: r.get(0)?,
            given: r.get(1)?,
        })
    };
    conn.query_row(sql, [id], read).optional().map_err(internal)
}

fn forget_old(conn: &Connection, now: i64) -> Result<(), SessionError> {
    conn.execute(
        "DELETE FROM session_runs WHERE started_at < ?1",
        [now - KEPT_SECS],
    )
    .map_err(internal)?;
    Ok(())
}

fn add(conn: &Connection, id: &str, session: &str, now: i64) -> Result<(), SessionError> {
    forget_old(conn, now)?;
    conn.execute(
        "INSERT INTO session_runs (id, session, given, started_at) VALUES (?1, ?2, 0, ?3)",
        params![id, session, now],
    )
    .map_err(internal)?;
    Ok(())
}

impl Sessions {
    pub async fn start_run(&self, run: NewRun, caller: Caller) -> StartedRun {
        let (this, id) = (self.clone(), run.id);
        let give = || async move {
            let started = this.give_run(run, caller).await;
            if started.run.is_err() {
                this.runs_given.forget(&id);
            }
            started
        };
        let started = self.runs_given.once(id, give).await;
        started.unwrap_or_else(|| StartedRun {
            run: Err(internal("starting a run failed")),
            session: String::new(),
            launch: None,
        })
    }

    async fn give_run(&self, run: NewRun, caller: Caller) -> StartedRun {
        let mut launch = None;
        let (id, key) = (run.id.to_string(), run.id.to_string());
        let (given, session) = match self.with_db(move |conn| find(conn, &key)).await {
            Ok(Some(kept)) if kept.given => (Ok(()), kept.session),
            Ok(Some(kept)) => (Err(SessionError::RunCutOff), kept.session),
            Ok(None) => {
                let session = match &run.to {
                    RunTo::New { .. } => Ulid::new().to_string(),
                    RunTo::Session(session) => session.clone(),
                };
                let given = self.give_new_run(run, &session, caller, &mut launch);
                (given.await, session)
            }
            Err(e) => (Err(e), String::new()),
        };
        let run = given.map(|()| RunView {
            id,
            session: session.clone(),
        });
        StartedRun {
            run,
            session,
            launch,
        }
    }

    async fn give_new_run(
        &self,
        run: NewRun,
        session: &str,
        caller: Caller,
        launch: &mut Option<Launch>,
    ) -> Result<(), SessionError> {
        if run.text.trim().is_empty() {
            return Err(SessionError::EmptyPrompt);
        }
        if self.live().asked_to_stop {
            return Err(SessionError::HubUpdating);
        }
        let (id, of_session, now) = (run.id.to_string(), session.to_string(), self.clock.now());
        let key = id.clone();
        self.with_db(move |conn| add(conn, &key, &of_session, now))
            .await?;
        let RunSchedule {
            id: schedule,
            name,
            machine,
        } = run.schedule;
        let work = Message::mail(Mail::from_schedule(name.as_str(), machine, run.text));
        let given = match run.to {
            RunTo::New {
                agent_id,
                cwd,
                model,
            } => {
                let opening = Opening {
                    id: session.to_string(),
                    agent_id: &agent_id,
                    cwd: &cwd,
                    title: name.clone(),
                    title_by_user: true,
                    lead: None,
                    schedule: Some(ScheduleName {
                        id: schedule,
                        name,
                        run: id.clone(),
                    }),
                    has_prompt: true,
                };
                let owner = new_owner(&caller);
                let new_launch = owner.launch();
                let opened = self.open_to_work(opening, model, work, owner).await;
                opened.map(|_| *launch = new_launch)
            }
            RunTo::Session(_) => match self.ready_for(session, caller, launch).await {
                Ok(()) => self.give_message(session, work).await,
                Err(e) => Err(e),
            },
        };
        match given {
            Ok(()) => self.keep_that_it_was_given(id).await,
            Err(_) => self.take_back_run(id).await,
        }
        given
    }

    async fn keep_that_it_was_given(&self, id: String) {
        let sql = "UPDATE session_runs SET given = 1 WHERE id = ?1";
        let key = id.clone();
        let kept = self.with_db(move |conn| conn.execute(sql, [key]).map_err(internal));
        if let Err(e) = kept.await {
            self.log
                .error(&format!("Couldn't keep that run {id} was given: {e}"));
        }
    }

    async fn take_back_run(&self, id: String) {
        let sql = "DELETE FROM session_runs WHERE id = ?1";
        let key = id.clone();
        let taken = self.with_db(move |conn| conn.execute(sql, [key]).map_err(internal));
        if let Err(e) = taken.await {
            self.log.error(&format!(
                "Couldn't take run {id} out, which failed to start: {e}"
            ));
        }
    }

    pub(crate) async fn forget_old_runs(&self) {
        let now = self.clock.now();
        if let Err(e) = self.with_db(move |conn| forget_old(conn, now)).await {
            self.log.error(&format!("Couldn't forget old runs: {e}"));
        }
    }
}

#[cfg(test)]
mod tests;
