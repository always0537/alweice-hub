use std::sync::Arc;

use hub_teams::act::{ActError, NewRun, RunSchedule, RunTo};
use rusqlite::TransactionBehavior;
use ulid::Ulid;

use super::memory::Kept;
use super::outside::{AGENT_GONE, Look, SESSION_GONE};
use super::script::{RESTARTED, text_of};
use super::{Run, Runs, Stage, store};
use crate::schedule::{Note, Now, Outcome, Problem, Schedule, Work};

const LATE_AFTER: i64 = 60;

pub(super) const GIVE_UP_AFTER: i64 = 9 * 60;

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

impl Carried {
    pub(super) fn new(runs: Arc<Runs>, run: Run) -> Carried {
        let cwd = match &run.config.target.work {
            Work::Folder(folder) => Some(folder.cwd.clone()),
            Work::Session(_) => None,
        };
        Carried { runs, run, cwd }
    }

    fn what_it_means(&self, code: &str, message: &str) -> Refusal {
        match code {
            "QUOTA_PAUSED" => Refusal::HoldsUp(Now::Quota),
            "HUB_UPDATING" => Refusal::HoldsUp(Now::Update),
            "CWD_NOT_FOUND" => Refusal::Gone(self.folder_gone(message)),
            "SESSION_NOT_FOUND" => Refusal::Gone(SESSION_GONE.to_string()),
            "AGENT_NOT_FOUND" => Refusal::Gone(AGENT_GONE.to_string()),
            "RUN_CUT_OFF" => Refusal::Fails(Problem::CutOff),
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
            text: text_of(
                &config.task,
                self.run.output.as_deref(),
                matches!(config.target.work, Work::Folder(_)),
            ),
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
        let Look::Here(here) = look else {
            self.is_there(look).await;
            return;
        };
        self.cwd = Some(here.cwd.clone());
        if self.run.stage == Stage::Script
            && let Some(command) = self.run.config.script.clone()
        {
            self.runs.show(&self.run.schedule).await;
            if !self.run_script(command, here).await {
                return;
            }
            self.run.stage = Stage::Starting;
        }
        self.hand_over(false).await;
    }

    pub(super) async fn go_on(mut self) {
        match self.run.stage {
            Stage::Script => {
                let why = RESTARTED.to_string();
                self.script_failed(why, Problem::CutOff).await;
            }
            Stage::Starting => self.hand_over(true).await,
        }
    }

    async fn sets_off(&mut self) {
        self.run.started_at = self.runs.now();
        self.keep().await;
    }

    async fn hand_over(&mut self, is_sent_again: bool) {
        match is_sent_again {
            true => self.sets_off().await,
            false => self.keep().await,
        }
        let mut sent_since = self.runs.now();
        loop {
            let run = self.to_hand_over();
            match self.runs.outside.start(self.machine(), run).await {
                Ok(started) => return self.has_started(started.session).await,
                Err(ActError::Unknown) => {}
                Err(ActError::Offline { .. }) => return self.wait_again().await,
                Err(ActError::Refused { code, message }) => {
                    match self.what_it_means(&code, &message) {
                        Refusal::HoldsUp(now) => {
                            if !self.may_start_after(now).await {
                                return;
                            }
                            self.sets_off().await;
                            sent_since = self.run.started_at;
                            continue;
                        }
                        Refusal::Gone(why) => return self.target_is_gone(why).await,
                        Refusal::Fails(problem) => return self.fail(message, problem).await,
                    }
                }
            }
            if self.runs.now() - sent_since >= GIVE_UP_AFTER {
                return self.fail(self.no_answer(), Problem::Offline).await;
            }
            self.runs.rest().await;
        }
    }

    pub(super) fn no_answer(&self) -> String {
        format!("{} did not answer.", self.run.config.target.machine_name)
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
            Look::Offline(_) => self.wait_again().await,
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

    async fn has_started(&mut self, session: String) {
        let at = self.run.started_at;
        self.finish(Outcome::Started {
            at,
            late: at - self.run.due_at > LATE_AFTER,
            session,
        })
        .await;
        self.leave().await;
    }

    pub(super) async fn fail(&mut self, why: String, problem: Problem) {
        self.finish(Outcome::Failed { why, problem }).await;
        self.leave().await;
    }

    pub(super) async fn target_is_gone(&mut self, why: String) {
        let pauses = self.pause(&why).await;
        let is_news = self.note_end(Outcome::Failed {
            why,
            problem: Problem::TargetGone,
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
        self.runs.outside.tell(schedule, name, None);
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

    pub(super) async fn wait_again(&self) {
        let put_back = || {
            let (run, schedules) = (self.run.clone(), self.runs.schedules.clone());
            let db = self.runs.schedules.db();
            async move {
                db.call(move |conn| {
                    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                    store::remove(&tx, &run.id)?;
                    let waits = schedules.wait_again(&tx, &run)?;
                    tx.commit()?;
                    Ok(waits)
                })
                .await
            }
        };
        let waits = self.runs.surely("let a run wait again", put_back).await;
        let schedule = &self.run.schedule;
        {
            let mut memory = self.runs.memory();
            memory.runs.remove(&self.run.id);
            if waits {
                memory.held_up.insert(schedule.clone(), Now::Offline);
            }
        }
        self.runs.show(schedule).await;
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
