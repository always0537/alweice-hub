use hub_agent_base::session::Mail;
use hub_live::caller::new_owner;
use hub_live::once::Once;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::json;
use ulid::Ulid;

use super::actor::Message;
use super::db::internal;
use super::live::{EndedBy, Opening};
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
    fn to_db(self) -> &'static str {
        match self {
            RunState::Working => "working",
            RunState::Done => "done",
            RunState::Failed => "failed",
            RunState::Stopped => "stopped",
            RunState::CutOff => "cut_off",
        }
    }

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

const KEPT_SECS: i64 = 30 * 24 * 60 * 60;

const NOT_TAKEN: &str = "The agent did not take it.";

pub(super) struct RunEnd {
    state: RunState,
    why: Option<String>,
}

impl RunEnd {
    pub(super) const DONE: RunEnd = RunEnd::of(RunState::Done);
    pub(super) const STOPPED: RunEnd = RunEnd::of(RunState::Stopped);
    pub(super) const CUT_OFF: RunEnd = RunEnd::of(RunState::CutOff);

    pub(super) fn of_return(ended_by: EndedBy) -> RunEnd {
        match ended_by {
            EndedBy::User => RunEnd::STOPPED,
            EndedBy::Agent => RunEnd::CUT_OFF,
        }
    }

    const fn of(state: RunState) -> RunEnd {
        RunEnd { state, why: None }
    }

    pub(super) fn failed(why: Option<String>) -> RunEnd {
        RunEnd {
            why,
            ..RunEnd::of(RunState::Failed)
        }
    }

    pub(super) fn not_taken(reason: Option<&str>) -> RunEnd {
        RunEnd::failed(Some(reason.unwrap_or(NOT_TAKEN).to_string()))
    }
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

fn forget_old(conn: &Connection, now: i64) -> Result<(), SessionError> {
    conn.execute(
        "DELETE FROM session_runs WHERE ended_at < ?1",
        [now - KEPT_SECS],
    )
    .map_err(internal)?;
    Ok(())
}

fn add(conn: &Connection, id: &str, session: &str, now: i64) -> Result<(), SessionError> {
    forget_old(conn, now)?;
    conn.execute(
        "INSERT INTO session_runs (id, session, started_at) VALUES (?1, ?2, ?3)",
        params![id, session, now],
    )
    .map_err(internal)?;
    Ok(())
}

fn end(
    conn: &Connection,
    ids: &[String],
    end: &RunEnd,
    now: i64,
) -> Result<Vec<RunView>, SessionError> {
    let mut stmt = conn
        .prepare(
            "UPDATE session_runs SET state = ?2, why = ?3, ended_at = ?4
             WHERE state = 'working' AND id IN (SELECT value FROM json_each(?1))
             RETURNING id, session, state, why",
        )
        .map_err(internal)?;
    let ids = json!(ids).to_string();
    stmt.query_map(params![ids, end.state.to_db(), end.why, now], view_of)
        .map_err(internal)?
        .collect::<rusqlite::Result<Vec<RunView>>>()
        .map_err(internal)
}

fn ids(
    conn: &Connection,
    of: &str,
    params: impl rusqlite::Params,
) -> Result<Vec<String>, SessionError> {
    let mut stmt = conn
        .prepare(&format!(
            "SELECT id FROM session_runs WHERE state = 'working' AND {of}"
        ))
        .map_err(internal)?;
    stmt.query_map(params, |r| r.get(0))
        .map_err(internal)?
        .collect::<rusqlite::Result<Vec<String>>>()
        .map_err(internal)
}

fn end_cut_off(
    conn: &Connection,
    returning: &[String],
    unread: &[String],
    now: i64,
) -> Result<Vec<RunView>, SessionError> {
    let cut_off = ids(
        conn,
        "NOT (session IN (SELECT value FROM json_each(?1))
              AND (is_read = 1 OR id IN (SELECT value FROM json_each(?2))))",
        [json!(returning).to_string(), json!(unread).to_string()],
    )?;
    forget_old(conn, now)?;
    end(conn, &cut_off, &RunEnd::CUT_OFF, now)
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

    pub(super) async fn note_run_read(&self, id: &str) {
        let key = id.to_string();
        let noted = self.with_db(move |conn| {
            conn.execute("UPDATE session_runs SET is_read = 1 WHERE id = ?1", [key])
                .map_err(internal)
        });
        if let Err(e) = noted.await {
            self.log
                .error(&format!("Couldn't note that run {id} was read: {e}"));
        }
    }

    pub(super) async fn end_runs(&self, ids: impl IntoIterator<Item = String>, how: RunEnd) {
        let ids: Vec<String> = ids.into_iter().collect();
        if ids.is_empty() || self.live().shutting_down {
            return;
        }
        let now = self.clock.now();
        let ended = self.with_db(move |conn| end(conn, &ids, &how, now)).await;
        self.tell_ended(ended);
    }

    pub(crate) async fn end_cut_off_runs(&self) {
        let (returning, unread) = {
            let live = self.live();
            let returning: Vec<String> = live.returning.keys().cloned().collect();
            let messages = live.returning.values().flat_map(|one| one.messages());
            let unread: Vec<String> = messages.filter_map(|one| one.run.clone()).collect();
            (returning, unread)
        };
        let now = self.clock.now();
        let ended = self
            .with_db(move |conn| end_cut_off(conn, &returning, &unread, now))
            .await;
        self.tell_ended(ended);
    }

    pub(super) async fn runs_cut_in(&self, session: &str) -> Vec<String> {
        let key = session.to_string();
        let cut = self.with_db(move |conn| ids(conn, "session = ?1 AND is_read = 1", [key]));
        cut.await.unwrap_or_else(|e| {
            self.log
                .error(&format!("Couldn't read the runs of session {session}: {e}"));
            Vec::new()
        })
    }

    pub(super) async fn runs_of_return(&self, session: &str) -> Vec<String> {
        let mut runs = self.runs_cut_in(session).await;
        let live = self.live();
        let messages = live.returning.get(session).into_iter();
        let messages = messages.flat_map(|one| one.messages());
        runs.extend(messages.filter_map(|one| one.run.clone()));
        runs
    }

    fn tell_ended(&self, ended: Result<Vec<RunView>, SessionError>) {
        match ended {
            Ok(ended) => {
                for run in ended {
                    self.publish("session.run", Some(&run.session), json!(run));
                }
            }
            Err(e) => self
                .log
                .error(&format!("Couldn't note how runs ended: {e}")),
        }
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
