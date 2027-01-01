use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rusqlite::TransactionBehavior;
use serde::{Deserialize, Serialize};
use tokio::sync::{Notify, watch};
use tokio::time::timeout;
use ulid::Ulid;

use crate::schedule::{LastRun, Note, Now, RunState, Schedule, Target};
use crate::{Due, SchedulesState};

mod carry;
mod memory;
pub(crate) mod outside;
mod script;
mod store;
#[cfg(test)]
mod tests;
pub(crate) mod this_hub;

use carry::Carried;
use memory::{Kept, Memory};
use outside::{Away, Here, Look, Outside};

const QUOTA: &str = "Quota";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Config {
    pub name: String,
    pub task: String,
    pub target: Target,
    pub script: Option<Vec<String>>,
    pub script_minutes: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stage {
    Script,
    Starting,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Run {
    pub id: String,
    pub schedule: String,
    pub config: Config,
    pub stage: Stage,
    pub output: Option<String>,
    pub due_at: i64,
    pub by_hand: bool,
    pub started_at: i64,
}

impl From<&Schedule> for Config {
    fn from(schedule: &Schedule) -> Config {
        Config {
            name: schedule.name.clone(),
            task: schedule.task.clone(),
            target: schedule.target.clone(),
            script: schedule.script.clone(),
            script_minutes: schedule.script_minutes,
        }
    }
}

pub(crate) struct Runs {
    schedules: SchedulesState,
    outside: Arc<dyn Outside>,
    look_every: Duration,
    closing: watch::Receiver<bool>,
    memory: Mutex<Memory>,
    showing: tokio::sync::Mutex<()>,
    wake: Notify,
}

impl Runs {
    pub(crate) fn new(
        schedules: SchedulesState,
        outside: Arc<dyn Outside>,
        closing: watch::Receiver<bool>,
    ) -> Arc<Runs> {
        Arc::new(Runs {
            look_every: schedules.look_every(),
            schedules,
            outside,
            closing,
            memory: Mutex::default(),
            showing: tokio::sync::Mutex::default(),
            wake: Notify::new(),
        })
    }

    fn memory(&self) -> MutexGuard<'_, Memory> {
        self.memory.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn now(&self) -> i64 {
        self.schedules.clock_now()
    }

    async fn rest(&self) {
        tokio::time::sleep(self.look_every).await;
    }

    fn log_failed<T>(&self, doing: &str, done: Result<T, String>) -> Option<T> {
        let why = |e: &String| {
            self.schedules
                .log()
                .error(&format!("Couldn't {doing}: {e}"))
        };
        done.inspect_err(why).ok()
    }

    async fn surely<T, F>(&self, doing: &str, act: impl Fn() -> F) -> T
    where
        F: Future<Output = Result<T, String>>,
    {
        loop {
            if let Some(done) = self.log_failed(doing, act().await) {
                return done;
            }
            self.rest().await;
        }
    }

    pub(crate) async fn run(self: Arc<Self>) {
        let mut closing = self.closing.clone();
        tokio::select! {
            biased;
            _ = closing.wait_for(|closing| *closing) => {}
            () = self.look_again_and_again() => {}
        }
    }

    async fn look_again_and_again(self: &Arc<Self>) {
        let mut changed = self.schedules.changed();
        self.go_on_with_the_kept().await;
        loop {
            self.look().await;
            tokio::select! {
                () = self.rest() => {}
                () = self.wake.notified() => {}
                _ = changed.changed() => {}
            }
        }
    }

    async fn go_on_with_the_kept(self: &Arc<Self>) {
        let read = || self.schedules.db().call(|conn| store::all(conn));
        let kept = self.surely("read the runs that are not over", read).await;
        for run in &kept {
            let (id, kept) = (run.id.clone(), Kept::new(run.clone()));
            self.memory().runs.insert(id, kept);
        }
        for run in kept {
            self.spawn(Carried::new(self.clone(), run).go_on());
        }
    }

    fn spawn(self: &Arc<Self>, doing: impl Future<Output = ()> + Send + 'static) {
        let mut closing = self.closing.clone();
        tokio::spawn(async move {
            tokio::select! {
                biased;
                _ = closing.wait_for(|closing| *closing) => {}
                () = doing => {}
            }
        });
    }

    async fn look(self: &Arc<Self>) {
        let due = self.schedules.due(self.now()).await;
        let due = self.log_failed("read which schedules are due", due);
        for due in due.unwrap_or_default() {
            let id = due.schedule.id.clone();
            if self.memory().looked_at.insert(id.clone()) {
                let this = self.clone();
                self.spawn(async move {
                    let begun = this.try_to_begin(&due).await;
                    this.memory().looked_at.remove(&id);
                    this.show(&id).await;
                    if let Some((run, look)) = begun {
                        Carried::new(this, run).begun(look).await;
                    }
                });
            }
        }
        for schedule in self.schedules.with_something_now() {
            self.show(&schedule).await;
        }
    }

    async fn try_to_begin(&self, due: &Due) -> Option<(Run, Look)> {
        if self.memory().is_blocked(&due.schedule.id) {
            return None;
        }
        let target = &due.schedule.target;
        let look = match self.outside.look(target).await {
            Look::Offline(away) => self.reach_or_wait(due, away).await?,
            look => look,
        };
        match &look {
            Look::Here(here) => {
                if let Some(now) = self.what_holds_up(target, here) {
                    self.hold_up(due, now).await;
                    return None;
                }
            }
            Look::NotReadYet => {
                let is_read = self.outside.is_read(&target.machine);
                if timeout(self.look_every, is_read).await.is_ok() {
                    self.wake.notify_one();
                }
                return None;
            }
            Look::Gone(_) | Look::Offline(_) => {}
        }
        Some((self.begin(due).await?, look))
    }

    async fn reach_or_wait(&self, due: &Due, mut away: Away) -> Option<Look> {
        let (id, target) = (&due.schedule.id, &due.schedule.target);
        self.memory().held_up.insert(id.clone(), Now::Offline);
        self.show(id).await;
        if !away.runs_another_version && self.schedules.is_first_try_to_reach(id) {
            self.outside.reach(&target.machine).await;
            match self.outside.look(target).await {
                Look::Offline(still_away) => away = still_away,
                look => return Some(look),
            }
        }
        let noted = self
            .schedules
            .waits_for_its_machine(&due.schedule, away.why());
        let noted = self.log_failed("note that a schedule waits", noted.await);
        if noted == Some(true) {
            let waits_for = Some(away.machine.as_str());
            self.outside.tell(id, &due.schedule.name, waits_for);
        }
        None
    }

    fn what_holds_up(&self, target: &Target, here: &Here) -> Option<Now> {
        let (machine, agent) = (&target.machine, &here.agent_id);
        let until = self.outside.out_of_quota_until(machine, agent);
        if until.is_some_and(|until| until > self.now()) {
            Some(Now::Quota)
        } else if self.outside.is_updating() {
            Some(Now::Update)
        } else {
            None
        }
    }

    async fn hold_up(&self, due: &Due, now: Now) {
        let id = &due.schedule.id;
        self.memory().held_up.insert(id.clone(), now);
        if now == Now::Quota {
            let run = due.schedule.run_to_go_on_with();
            self.note_no_quota(&due.schedule, run, due.since).await;
        }
    }

    async fn note_no_quota(&self, schedule: &Schedule, run: Option<&str>, at: i64) {
        let not_run = LastRun {
            run: run.map(str::to_string),
            at,
            late: false,
            state: RunState::NotRun,
            why: Some(QUOTA.to_string()),
            session: None,
        };
        if schedule.last_run() == Some(&not_run) {
            return;
        }
        let note = Note {
            last_run: Some(not_run),
            ..Note::default()
        };
        let noted = self.schedules.note(&schedule.id, note).await;
        self.log_failed("note that a schedule did not run", noted);
    }

    async fn begin(&self, due: &Due) -> Option<Run> {
        let (id, target) = (due.schedule.id.clone(), due.schedule.target.clone());
        let (schedules, now) = (self.schedules.clone(), self.now());
        let begun = self.schedules.db().call(move |conn| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let schedule = crate::store::one(&tx, &id)?;
            let Some(schedule) = schedule.filter(|schedule| schedule.target == target) else {
                return Ok(None);
            };
            let Some(waiting) = schedule.waiting.clone() else {
                return Ok(None);
            };
            let (run, output) = match waiting.again {
                Some(again) => (again.run, again.output),
                None => (Ulid::new().to_string(), None),
            };
            let run = Run {
                id: run,
                config: Config::from(&schedule),
                stage: match (&schedule.script, &output) {
                    (Some(_), None) => Stage::Script,
                    (Some(_), Some(_)) | (None, _) => Stage::Starting,
                },
                schedule: id,
                output,
                due_at: waiting.since,
                by_hand: waiting.by_user,
                started_at: now,
            };
            store::write(&tx, &run)?;
            if !schedules.begin(&tx, &run.schedule, &run.id)? {
                return Ok(None);
            }
            tx.commit()?;
            Ok(Some(run))
        });
        let run = self.log_failed("begin a run", begun.await)??;
        let mut memory = self.memory();
        memory.held_up.remove(&run.schedule);
        let kept = Kept::new(run.clone());
        memory.runs.insert(run.id.clone(), kept);
        Some(run)
    }

    async fn show(&self, schedule: &str) {
        let _one_at_a_time = self.showing.lock().await;
        let read = self.schedules.get(schedule).await;
        let Some(known) = self.log_failed("read a schedule", read) else {
            return;
        };
        let Some(known) = known else {
            self.memory().held_up.remove(schedule);
            return;
        };
        let now = self.memory().now_of(schedule, known.waiting.is_some());
        if self.schedules.now_of(schedule) == now {
            return;
        }
        let note = Note {
            now: Some(now),
            ..Note::default()
        };
        let noted = self.schedules.note(schedule, note).await;
        self.log_failed("note what a schedule does now", noted);
    }
}
