use std::sync::Arc;

use hub_teams::act::{self, NewRun, RunSchedule, RunStatus, RunTo};
use ulid::Ulid;

use super::{Run, Runs, Stage, store};
use crate::schedule::{LastRun, Note, Outcome, Problem, RunState, Work};

const LATE_AFTER: i64 = 60;

const AGENT_FAILED: &str = "The agent stopped with an error.";
const CUT_OFF: &str = "The Hub stopped while it worked.";

pub(super) struct Carried {
    pub(super) runs: Arc<Runs>,
    pub(super) run: Run,
}

pub(super) fn outcome_of(status: &RunStatus) -> Option<Outcome> {
    match status.state {
        act::RunState::Working => None,
        act::RunState::Done => Some(Outcome::Done),
        act::RunState::Stopped => Some(Outcome::Stopped),
        act::RunState::Failed => Some(Outcome::Failed {
            why: status.why.clone().unwrap_or(AGENT_FAILED.to_string()),
            problem: None,
        }),
        act::RunState::CutOff => Some(Outcome::Failed {
            why: CUT_OFF.to_string(),
            problem: Some(Problem::CutOff),
        }),
    }
}

impl Carried {
    pub(super) fn machine(&self) -> &str {
        &self.run.config.target.machine
    }

    pub(super) fn id(&self) -> Ulid {
        Ulid::from_string(&self.run.id).unwrap_or_default()
    }

    fn to_hand_over(&self) -> NewRun {
        let config = &self.run.config;
        NewRun {
            id: self.id(),
            schedule: RunSchedule {
                id: self.run.schedule.clone(),
                name: config.name.clone(),
                machine: self.runs.schedules.computer_name().to_string(),
            },
            text: config.task.clone(),
            to: match &config.target.work {
                Work::Session(session) => RunTo::Session(session.clone()),
                Work::Folder(folder) => RunTo::New {
                    agent_id: folder.agent_id.clone(),
                    cwd: folder.cwd.clone(),
                    model: folder.model.clone(),
                },
            },
        }
    }

    pub(super) async fn begun(mut self) {
        if self.hand_over().await {
            self.follow().await;
        }
    }

    async fn hand_over(&mut self) -> bool {
        self.run.started_at = self.runs.now();
        self.keep().await;
        let run = self.to_hand_over();
        match self.runs.outside.start(self.machine(), run).await {
            Ok(status) => {
                self.works_in(status.session).await;
                true
            }
            Err(e) => {
                let why = e.to_string();
                self.fail(why, Problem::CannotStart).await;
                false
            }
        }
    }

    async fn works_in(&mut self, session: String) {
        self.run.session = Some(session.clone());
        self.run.stage = Stage::Working;
        self.keep().await;
        let working = LastRun {
            run: Some(self.run.id.clone()),
            at: self.run.started_at,
            late: self.run.started_at - self.run.due_at > LATE_AFTER,
            state: RunState::Working,
            why: None,
            session: Some(session),
        };
        self.note(Note {
            last_run: Some(working),
            ..Note::default()
        })
        .await;
    }

    async fn follow(mut self) {
        let mut news = self.runs.outside.run_news();
        loop {
            let status = self.runs.outside.status(self.machine(), self.id()).await;
            if let Some(outcome) = status.ok().as_ref().and_then(outcome_of) {
                self.finish(outcome).await;
                self.leave().await;
                self.runs.outside.forget(self.machine(), self.id()).await;
                return;
            }
            tokio::select! {
                () = self.runs.rest() => {}
                _ = news.changed() => {}
            }
        }
    }

    pub(super) async fn fail(&mut self, why: String, problem: Problem) {
        let problem = Some(problem);
        self.finish(Outcome::Failed { why, problem }).await;
        self.leave().await;
    }

    pub(super) async fn finish(&mut self, outcome: Outcome) {
        let (schedules, run) = (&self.runs.schedules, &self.run);
        let finish = || schedules.finish(&run.schedule, &run.id, outcome.clone());
        self.runs.surely("note how a run ended", finish).await;
    }

    pub(super) async fn note(&self, note: Note) {
        let noted = self.runs.schedules.note(&self.run.schedule, note).await;
        self.runs.log_failed("note how a run is", noted);
    }

    pub(super) async fn keep(&self) {
        let run = self.run.clone();
        if let Some(kept) = self.runs.memory().runs.get_mut(&run.id) {
            kept.run = run.clone();
        }
        let kept = self.runs.schedules.db();
        let kept = kept.call(move |conn| store::write(conn, &run)).await;
        self.runs.log_failed("keep how far a run is", kept);
        self.runs.show(&self.run.schedule).await;
    }

    pub(super) async fn leave(&self) {
        let remove = || {
            let id = self.run.id.clone();
            let db = self.runs.schedules.db();
            async move { db.call(move |conn| store::remove(conn, &id)).await }
        };
        self.runs
            .surely("take out a run that is over", remove)
            .await;
        self.runs.memory().runs.remove(&self.run.id);
        self.runs.show(&self.run.schedule).await;
        self.runs.wake.notify_one();
    }
}
