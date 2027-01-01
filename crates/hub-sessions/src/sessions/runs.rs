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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    Working,
    Done,
    Failed,
    Stopped,
    CutOff,
}

impl RunState {
    fn from_db(value: &str) -> RunState {
        match value {
            "working" => RunState::Working,
            "done" => RunState::Done,
            "stopped" => RunState::Stopped,
            "cut_off" => RunState::CutOff,
            _ => RunState::Failed,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RunView {
    pub id: String,
    pub session: String,
    pub state: RunState,
    pub why: Option<String>,
}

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

pub struct StartedRun {
    pub run: Result<RunView, SessionError>,
    pub session: String,
    pub launch: Option<Launch>,
}

#[derive(Clone)]
pub(super) struct GivenRun {
    given: Result<(), SessionError>,
    session: String,
    launch: Option<Launch>,
}

pub(super) type RunsGiven = Once<Ulid, GivenRun>;

fn view_of(r: &rusqlite::Row) -> rusqlite::Result<RunView> {
    let state: String = r.get(2)?;
    Ok(RunView {
        id: r.get(0)?,
        session: r.get(1)?,
        state: RunState::from_db(&state),
        why: r.get(3)?,
    })
}

fn find(conn: &Connection, id: &str) -> Result<Option<RunView>, SessionError> {
    conn.query_row(
        "SELECT id, session, state, why FROM session_runs WHERE id = ?1",
        [id],
        view_of,
    )
    .optional()
    .map_err(internal)
}

fn add(conn: &Connection, id: &str, session: &str, now: i64) -> Result<(), SessionError> {
    conn.execute(
        "INSERT INTO session_runs (id, session, started_at) VALUES (?1, ?2, ?3)",
        params![id, session, now],
    )
    .map_err(internal)?;
    Ok(())
}

fn delete(conn: &Connection, id: &str) -> Result<bool, SessionError> {
    let deleted = conn
        .execute("DELETE FROM session_runs WHERE id = ?1", [id])
        .map_err(internal)?;
    Ok(deleted > 0)
}

impl Sessions {
    pub async fn start_run(&self, run: NewRun, caller: Caller) -> StartedRun {
        let (this, id) = (self.clone(), run.id);
        let give = || async move {
            let given = this.give_run(run, caller).await;
            if given.given.is_err() {
                this.runs_given.forget(&id);
            }
            given
        };
        let given = self.runs_given.once(id, give).await;
        let given = given.unwrap_or_else(|| GivenRun {
            given: Err(internal("starting a run failed")),
            session: String::new(),
            launch: None,
        });
        StartedRun {
            run: match given.given {
                Ok(()) => self.run_status(&id.to_string()).await,
                Err(e) => Err(e),
            },
            session: given.session,
            launch: given.launch,
        }
    }

    async fn give_run(&self, run: NewRun, caller: Caller) -> GivenRun {
        let mut launch = None;
        let (given, session) = match self.run_status(&run.id.to_string()).await {
            Ok(known) => (Ok(()), known.session),
            Err(SessionError::RunNotFound) => {
                let session = match &run.to {
                    RunTo::New { .. } => Ulid::new().to_string(),
                    RunTo::Session(session) => session.clone(),
                };
                let given = self.give_new_run(run, &session, caller, &mut launch);
                (given.await, session)
            }
            Err(e) => (Err(e), String::new()),
        };
        GivenRun {
            given,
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
        let work = Message::of_run(
            id.clone(),
            Mail::from_schedule(name.as_str(), machine, run.text),
        );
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
                    schedule: Some(ScheduleName { id: schedule, name }),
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
        if given.is_err() {
            self.take_back_run(&id).await;
        }
        given
    }

    async fn take_back_run(&self, id: &str) {
        match self.forget_run(id).await {
            Ok(()) | Err(SessionError::RunNotFound) => {}
            Err(e) => self.log.error(&format!(
                "Couldn't take run {id} out, which failed to start: {e}"
            )),
        }
    }

    pub async fn run_status(&self, id: &str) -> Result<RunView, SessionError> {
        let key = id.to_string();
        let found = self.with_db(move |conn| find(conn, &key)).await?;
        found.ok_or(SessionError::RunNotFound)
    }

    pub async fn forget_run(&self, id: &str) -> Result<(), SessionError> {
        let key = id.to_string();
        match self.with_db(move |conn| delete(conn, &key)).await? {
            true => Ok(()),
            false => Err(SessionError::RunNotFound),
        }
    }
}

#[cfg(test)]
mod tests;
