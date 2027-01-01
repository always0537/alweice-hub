use std::sync::Arc;

use hub_teams::act::{self, ActError, NewRun, RunSchedule, RunStatus, RunTo};
use ulid::Ulid;

use super::outside::Here;
use super::script::with_output;
use super::{Run, Runs, Stage, store};
use crate::schedule::{LastRun, Note, Now, Outcome, Problem, RunState, Schedule, Work};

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

fn what_holds_up(refused: &ActError) -> Option<Now> {
    let ActError::Refused { code, .. } = refused else {
        return None;
    };
    match code.as_str() {
        "QUOTA_PAUSED" => Some(Now::Quota),
        "HUB_UPDATING" => Some(Now::Update),
        _ => None,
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
            text: match &self.run.output {
                Some(output) => with_output(&config.task, output),
                None => config.task.clone(),
            },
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

    pub(super) async fn begun(mut self, here: Here) {
        if let Some(command) = self.run.config.script.clone() {
            self.runs.show(&self.run.schedule).await;
            if !self.run_script(command, here).await {
                return;
            }
            self.run.stage = Stage::Starting;
        }
        if self.hand_over().await {
            self.follow().await;
        }
    }

    async fn hand_over(&mut self) -> bool {
        loop {
            self.run.started_at = self.runs.now();
            self.keep().await;
            let run = self.to_hand_over();
            match self.runs.outside.start(self.machine(), run).await {
                Ok(status) => {
                    self.works_in(status.session).await;
                    return true;
                }
                Err(e) => {
                    let Some(now) = what_holds_up(&e) else {
                        self.fail(e.to_string(), Problem::CannotStart).await;
                        return false;
                    };
                    if !self.may_start_after(now).await {
                        return false;
                    }
                }
            }
        }
    }

    async fn may_start_after(&mut self, now: Now) -> bool {
        let mut changed = self.runs.schedules.changed();
        let mut held_up = Some(now);
        while let Some(now) = held_up {
            self.is_held_up(Some(now)).await;
            tokio::select! {
                () = self.runs.rest() => {}
                _ = changed.changed() => {}
            }
            if self.is_called_off().await {
                self.leave().await;
                return false;
            }
            let target = &self.run.config.target;
            let here = self.runs.outside.look(target).await;
            held_up = self.runs.what_holds_up(target, &here);
        }
        self.is_held_up(None).await;
        true
    }

    async fn is_held_up(&self, now: Option<Now>) {
        if let Some(kept) = self.runs.memory().runs.get_mut(&self.run.id) {
            kept.held_up = now;
        }
        if now == Some(Now::Quota)
            && let Some(Some(schedule)) = self.read_schedule().await
        {
            let (run, at) = (Some(self.run.id.as_str()), self.run.due_at);
            self.runs.note_no_quota(&schedule, run, at).await;
        }
        self.runs.show(&self.run.schedule).await;
    }

    async fn read_schedule(&self) -> Option<Option<Schedule>> {
        let read = self.runs.schedules.get(&self.run.schedule).await;
        self.runs.log_failed("read the schedule of a run", read)
    }

    async fn is_called_off(&self) -> bool {
        match self.read_schedule().await {
            Some(Some(schedule)) => schedule.paused.is_some() && !self.run.by_hand,
            Some(None) => true,
            None => false,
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
