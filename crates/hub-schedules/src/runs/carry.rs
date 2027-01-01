use std::sync::Arc;

use hub_teams::act::{self, ActError, NewRun, RunSchedule, RunStatus, RunTo};
use ulid::Ulid;

use super::memory::Kept;
use super::outside::{AGENT_GONE, Look, SESSION_GONE};
use super::script::with_output;
use super::{Run, Runs, Stage, store};
use crate::schedule::{LastRun, Note, Now, Outcome, Problem, RunState, Schedule, Work};

const LATE_AFTER: i64 = 60;

const AGENT_FAILED: &str = "The agent stopped with an error.";
const CUT_OFF: &str = "The Hub stopped while it worked.";

pub(super) struct Carried {
    pub(super) runs: Arc<Runs>,
    pub(super) run: Run,
    cwd: Option<String>,
}

enum Refusal {
    HoldsUp(Now),
    Gone(String),
    Fails(Problem),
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
    pub(super) fn new(runs: Arc<Runs>, run: Run) -> Carried {
        let cwd = match &run.config.target.work {
            Work::Folder(folder) => Some(folder.cwd.clone()),
            Work::Session(_) => None,
        };
        Carried { runs, run, cwd }
    }

    fn what_it_means(&self, refused: &ActError) -> Refusal {
        let (code, message) = match refused {
            ActError::Refused { code, message } => (code.as_str(), message),
            ActError::Offline { .. } => return Refusal::Fails(Problem::Offline),
            ActError::Unknown => return Refusal::Fails(Problem::CannotStart),
        };
        match code {
            "QUOTA_PAUSED" => Refusal::HoldsUp(Now::Quota),
            "HUB_UPDATING" => Refusal::HoldsUp(Now::Update),
            "CWD_NOT_FOUND" => Refusal::Gone(self.folder_gone(message)),
            "SESSION_NOT_FOUND" => Refusal::Gone(SESSION_GONE.to_string()),
            "AGENT_NOT_FOUND" => Refusal::Gone(AGENT_GONE.to_string()),
            _ => Refusal::Fails(Problem::CannotStart),
        }
    }

    pub(super) fn folder_gone(&self, told: &str) -> String {
        let cwd = self.cwd.as_ref();
        cwd.map_or_else(
            || told.to_string(),
            |cwd| format!("The folder is gone: {cwd}"),
        )
    }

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

    pub(super) async fn begun(mut self, look: Look) {
        let here = match look {
            Look::Here(here) => here,
            other => return drop(self.is_there(other).await),
        };
        self.cwd = Some(here.cwd.clone());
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
                Err(e) => match self.what_it_means(&e) {
                    Refusal::HoldsUp(now) => {
                        if !self.may_start_after(now).await {
                            return false;
                        }
                    }
                    Refusal::Gone(why) => {
                        self.target_is_gone(why).await;
                        return false;
                    }
                    Refusal::Fails(problem) => {
                        self.fail(e.to_string(), problem).await;
                        return false;
                    }
                },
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
            match self.runs.outside.look(target).await {
                Look::Here(here) => held_up = self.runs.what_holds_up(target, &here),
                other => {
                    if !self.is_there(other).await {
                        return false;
                    }
                }
            }
        }
        self.is_held_up(None).await;
        true
    }

    async fn is_there(&mut self, look: Look) -> bool {
        match look {
            Look::Here(_) | Look::NotReadYet => return true,
            Look::Gone(why) => self.target_is_gone(why).await,
            Look::Offline(machine) => {
                let e = ActError::Offline { machine };
                self.fail(e.to_string(), Problem::Offline).await;
            }
        }
        false
    }

    async fn is_held_up(&self, now: Option<Now>) {
        self.change_kept(|kept| kept.held_up = now);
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

    pub(super) async fn fail(&mut self, why: String, problem: Problem) {
        let problem = Some(problem);
        self.finish(Outcome::Failed { why, problem }).await;
        self.leave().await;
    }

    pub(super) async fn target_is_gone(&mut self, why: String) {
        let pauses = self.pause(&why).await;
        let is_news = self.note_end(Outcome::Failed {
            why,
            problem: Some(Problem::TargetGone),
        });
        if is_news.await || pauses {
            self.tell();
        }
        self.leave().await;
    }

    async fn pause(&self, why: &str) -> bool {
        let schedule = self.read_schedule().await.flatten();
        if !schedule.is_some_and(|now| now.target == self.run.config.target) {
            return false;
        }
        let pause = || self.runs.schedules.pause(&self.run.schedule, why);
        self.runs.surely("pause a schedule", pause).await
    }

    pub(super) async fn finish(&mut self, outcome: Outcome) {
        if self.note_end(outcome).await {
            self.tell();
        }
    }

    async fn note_end(&self, outcome: Outcome) -> bool {
        let (schedules, run) = (&self.runs.schedules, &self.run);
        let finish = || schedules.finish(&run.schedule, &run.id, outcome.clone());
        self.runs.surely("note how a run ended", finish).await
    }

    fn tell(&self) {
        let (schedule, name) = (&self.run.schedule, &self.run.config.name);
        self.runs.outside.tell(schedule, name);
    }

    pub(super) async fn note(&self, note: Note) {
        let noted = self.runs.schedules.note(&self.run.schedule, note).await;
        self.runs.log_failed("note how a run is", noted);
    }

    pub(super) fn change_kept<T>(&self, change: impl FnOnce(&mut Kept) -> T) -> Option<T> {
        self.runs.memory().runs.get_mut(&self.run.id).map(change)
    }

    pub(super) async fn keep(&self) {
        let run = self.run.clone();
        self.change_kept(|kept| kept.run = run.clone());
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
