use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use hub_base::bus::Bus;
use hub_base::clock::Clock;
use hub_base::error::{self, ApiError};
use hub_base::log::Log;
use hub_base::{Db, PartEnv};
use hub_live::tool::AgentTool;
use hub_machines::machines::Machines;
use hub_machines::machines::datalink::LOCAL;
use hub_machines::messages::{Asker, Messages, OwnerTools};
use hub_teams::{Machine, TeamsState};
use jiff::tz::TimeZone;
use rusqlite::{Connection, TransactionBehavior};
use serde_json::json;
use tokio::sync::watch;
use ulid::Ulid;

use crate::runs::this_hub::ThisHub;
use crate::runs::{self, Run};
use crate::schedule::{Button, Kept, Note, Now, Outcome, Report, Runs, Schedule, Target};
use crate::scripts::Scripts;
use crate::times::When;
use crate::tools::{self, ScheduleTools};
use crate::view::{Around, ScheduleView};
use crate::{Deps, FoldersHere, Hooks, folders, store};

#[cfg(test)]
mod tests;

const CHANGED: &str = "schedule.changed";
const REMOVED: &str = "schedule.removed";

pub(crate) struct Inner {
    db: Db,
    pub(crate) clock: Arc<dyn Clock>,
    log: Log,
    bus: Weak<Bus>,
    machines: Arc<Machines>,
    asker: Asker,
    pub(crate) teams: TeamsState,
    folders: Arc<dyn FoldersHere>,
    scripts: Scripts,
    computer_name: String,
    this_hub: Arc<ThisHub>,
    closing: watch::Receiver<bool>,
    hooks: Hooks,
    now: Mutex<HashMap<String, Now>>,
    tried_to_reach: Mutex<HashSet<String>>,
    changes: watch::Sender<u64>,
}

#[derive(Clone)]
pub struct SchedulesState(pub(crate) Arc<Inner>);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Due {
    pub schedule: Schedule,
    pub since: i64,
    pub by_user: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NewSchedule {
    pub name: String,
    pub task: String,
    pub when: When,
    pub target: Target,
    pub script: Option<Vec<String>>,
    pub script_minutes: u32,
    pub counts_from: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Edit {
    pub name: Option<String>,
    pub task: Option<String>,
    pub when: Option<(When, i64)>,
    pub target: Option<Target>,
    pub script: Option<Option<Vec<String>>>,
    pub script_minutes: Option<u32>,
}

impl Edit {
    fn make(self, schedule: &mut Schedule) {
        if let Some(name) = self.name {
            schedule.name = name;
        }
        if let Some(task) = self.task {
            schedule.task = task;
        }
        if let Some((when, counts_from)) = self.when {
            schedule.come_at(when, counts_from);
        }
        if let Some(target) = self.target {
            schedule.aim_at(target);
        }
        if let Some(script) = self.script {
            schedule.check_with(script);
        }
        if let Some(minutes) = self.script_minutes {
            schedule.script_minutes = minutes;
        }
    }
}

impl Inner {
    pub(crate) fn zone(&self) -> TimeZone {
        self.hooks.zone()
    }

    pub(crate) async fn check_folder(
        &self,
        machine: &Machine,
        folder: &str,
    ) -> Result<String, String> {
        folders::check(&*self.folders, &self.asker, machine, folder).await
    }

    fn now(&self) -> MutexGuard<'_, HashMap<String, Now>> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn tried_to_reach(&self) -> MutexGuard<'_, HashSet<String>> {
        let tried = self.tried_to_reach.lock();
        tried.unwrap_or_else(PoisonError::into_inner)
    }

    fn may_reach_again(&self, schedule: &str) {
        self.tried_to_reach().remove(schedule);
    }

    fn view(&self, schedule: &Schedule) -> ScheduleView {
        let machine = &schedule.target.machine;
        let machine_name = if machine == LOCAL {
            Some(self.computer_name.clone())
        } else {
            self.machines.get(machine).map(|machine| machine.name)
        };
        let around = Around {
            at: self.clock.now(),
            zone: &self.zone(),
            now: self.now().get(&schedule.id).copied(),
            machine_name,
        };
        ScheduleView::of(schedule, around)
    }

    fn publish(&self, kind: &str, data: serde_json::Value) {
        if let Some(bus) = self.bus.upgrade() {
            bus.publish(kind, None, data);
        }
    }

    fn tell(&self, schedule: &Schedule, kept: Kept) {
        match kept {
            Kept::Changed => self.publish(CHANGED, json!(self.view(schedule))),
            Kept::Untouched => {}
            Kept::Removed => {
                self.now().remove(&schedule.id);
                self.publish(REMOVED, json!({ "id": schedule.id }));
            }
        }
    }

    fn wake(&self) {
        self.changes.send_modify(|changes| *changes += 1);
    }
}

impl SchedulesState {
    pub(crate) fn new(env: &PartEnv, deps: Deps, hooks: Hooks) -> SchedulesState {
        let scripts = Scripts::new(env, &deps.machines, &hooks);
        let this_hub = ThisHub {
            machines: deps.machines.clone(),
            teams: deps.teams.clone(),
            scripts: scripts.clone(),
            notices: deps.notices,
        };
        SchedulesState(Arc::new(Inner {
            db: env.db.clone(),
            clock: env.clock.clone(),
            log: env.log.clone(),
            bus: Arc::downgrade(&env.bus),
            machines: deps.machines.machines.clone(),
            asker: deps.machines.asker(),
            teams: deps.teams,
            folders: deps.folders,
            scripts,
            this_hub: Arc::new(this_hub),
            closing: env.closing.clone(),
            computer_name: env.config.computer_name.clone(),
            hooks,
            now: Mutex::default(),
            tried_to_reach: Mutex::default(),
            changes: watch::Sender::new(0),
        }))
    }

    pub fn start(&self) {
        let (this_hub, closing) = (self.0.this_hub.clone(), self.0.closing.clone());
        tokio::spawn(runs::Runs::new(self.clone(), this_hub, closing).run());
    }

    pub fn scripts(&self) -> &Scripts {
        &self.0.scripts
    }

    pub fn tools(&self, messages: &Arc<Messages>) -> Vec<Arc<dyn AgentTool>> {
        tools::given(&Arc::downgrade(messages))
    }

    pub fn owner_tools(&self) -> Arc<dyn OwnerTools> {
        Arc::new(ScheduleTools(Arc::downgrade(&self.0)))
    }

    #[cfg(test)]
    pub(crate) fn this_hub(&self) -> &ThisHub {
        &self.0.this_hub
    }

    pub(crate) fn db(&self) -> &Db {
        &self.0.db
    }

    pub(crate) fn log(&self) -> &Log {
        &self.0.log
    }

    pub(crate) fn closing(&self) -> watch::Receiver<bool> {
        self.0.closing.clone()
    }

    pub(crate) fn clock_now(&self) -> i64 {
        self.0.clock.now()
    }

    pub(crate) fn look_every(&self) -> Duration {
        self.0.hooks.look_every()
    }

    pub(crate) fn computer_name(&self) -> &str {
        &self.0.computer_name
    }

    pub(crate) fn now_of(&self, schedule: &str) -> Option<Now> {
        self.0.now().get(schedule).copied()
    }

    pub(crate) fn with_something_now(&self) -> Vec<String> {
        self.0.now().keys().cloned().collect()
    }

    pub(crate) fn internal(&self, context: &str, err: impl std::fmt::Display) -> ApiError {
        error::internal(&self.0.log, context, err)
    }

    async fn act<T: Send + 'static>(
        &self,
        id: &str,
        act: impl FnOnce(&Inner, &mut Schedule) -> (Kept, T) + Send + 'static,
    ) -> Result<Option<(ScheduleView, T)>, String> {
        self.act_then(id, act, |_| {}).await
    }

    async fn act_then<T: Send + 'static>(
        &self,
        id: &str,
        act: impl FnOnce(&Inner, &mut Schedule) -> (Kept, T) + Send + 'static,
        once_kept: impl FnOnce(&Inner) + Send + 'static,
    ) -> Result<Option<(ScheduleView, T)>, String> {
        let (inner, id) = (self.0.clone(), id.to_string());
        let acted = self.0.db.call(move |conn| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let Some(mut schedule) = store::one(&tx, &id)? else {
                return Ok(None);
            };
            let (kept, told) = act(&inner, &mut schedule);
            match kept {
                Kept::Changed => store::write(&tx, &schedule)?,
                Kept::Untouched => {}
                Kept::Removed => store::remove(&tx, &id)?,
            }
            tx.commit()?;
            once_kept(&inner);
            inner.tell(&schedule, kept);
            Ok(Some((inner.view(&schedule), told)))
        });
        acted.await
    }

    async fn act_and_wake(
        &self,
        id: &str,
        act: impl FnOnce(&Inner, &mut Schedule) -> Kept + Send + 'static,
    ) -> Result<Option<ScheduleView>, String> {
        let acted = self.act(id, |inner, schedule| (act(inner, schedule), ()));
        let acted = acted.await?;
        if acted.is_some() {
            self.0.wake();
        }
        Ok(acted.map(|(view, ())| view))
    }

    pub(crate) async fn list(&self) -> Result<(Vec<ScheduleView>, u64), String> {
        self.list_where(|_| true).await
    }

    pub(crate) async fn list_where(
        &self,
        is_wanted: impl Fn(&Schedule) -> bool + Send + 'static,
    ) -> Result<(Vec<ScheduleView>, u64), String> {
        let inner = self.0.clone();
        let listed = self.0.db.call(move |conn| {
            let all = store::all(conn)?;
            let wanted = all.iter().filter(|schedule| is_wanted(schedule));
            let views = wanted.map(|schedule| inner.view(schedule)).collect();
            Ok((views, inner.bus.upgrade().map_or(0, |bus| bus.seq())))
        });
        listed.await
    }

    pub(crate) async fn create(&self, new: NewSchedule) -> Result<ScheduleView, String> {
        let schedule = Schedule {
            id: Ulid::new().to_string(),
            name: new.name,
            task: new.task,
            when: new.when,
            target: new.target,
            script: new.script,
            script_minutes: new.script_minutes,
            checked_until: new.counts_from,
            paused: None,
            waiting: None,
            last_check: None,
            runs: Runs::default(),
            last_problem: None,
        };
        let inner = self.0.clone();
        let created = self.0.db.call(move |conn| {
            store::write(conn, &schedule)?;
            inner.tell(&schedule, Kept::Changed);
            Ok(inner.view(&schedule))
        });
        let created = created.await?;
        self.0.wake();
        Ok(created)
    }

    pub(crate) async fn edit(&self, id: &str, edit: Edit) -> Result<Option<ScheduleView>, String> {
        let edited = self.act_and_wake(id, move |inner, schedule| {
            let before = (schedule.when.clone(), schedule.target.clone());
            edit.make(schedule);
            if before != (schedule.when.clone(), schedule.target.clone()) {
                inner.may_reach_again(&schedule.id);
            }
            Kept::Changed
        });
        edited.await
    }

    pub(crate) async fn delete(&self, id: &str) -> Result<bool, String> {
        let deleted = self.act_and_wake(id, |_, _| Kept::Removed).await?;
        Ok(deleted.is_some())
    }

    pub(crate) async fn press(
        &self,
        id: &str,
        button: Button,
    ) -> Result<Option<ScheduleView>, String> {
        let pressed = self.act_and_wake(id, move |inner, schedule| {
            let waits_for_its_machine = inner.now().get(&schedule.id) == Some(&Now::Offline);
            schedule.press(button, inner.clock.now(), &inner.zone());
            if button == Button::Pause && waits_for_its_machine {
                schedule.waiting = None;
            }
            if button != Button::Resume {
                inner.may_reach_again(&schedule.id);
            }
            Kept::Changed
        });
        pressed.await
    }

    pub async fn due(&self, now: i64) -> Result<Vec<Due>, String> {
        let inner = self.0.clone();
        let looked = self.0.db.call(move |conn| {
            let zone = inner.zone();
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let (mut due, mut come) = (Vec::new(), Vec::new());
            for before in store::all(&tx)? {
                let mut schedule = before.clone();
                let has_come = schedule.look(now, &zone);
                if schedule.checked_until != before.checked_until {
                    store::write(&tx, &schedule)?;
                }
                if has_come {
                    come.push(schedule.clone());
                }
                let waiting = schedule.waiting.as_ref();
                if let Some((since, by_user)) = waiting.map(|one| (one.since, one.by_user)) {
                    due.push(Due {
                        schedule,
                        since,
                        by_user,
                    });
                }
            }
            tx.commit()?;
            let still_waits = |id: &String| due.iter().any(|due| due.schedule.id == *id);
            inner.tried_to_reach().retain(still_waits);
            for schedule in &come {
                inner.tell(schedule, Kept::Changed);
            }
            Ok(due)
        });
        looked.await
    }

    #[must_use = "nothing may wait to run any more"]
    pub fn begin(&self, conn: &Connection, schedule: &str, run: &str) -> rusqlite::Result<bool> {
        let Some(mut schedule) = store::one(conn, schedule)? else {
            return Ok(false);
        };
        let has_begun = schedule.begin(run, self.0.clock.now(), &self.0.zone());
        if has_begun {
            store::write(conn, &schedule)?;
            self.0.may_reach_again(&schedule.id);
        }
        Ok(has_begun)
    }

    pub(crate) fn wait_again(&self, conn: &Connection, run: &Run) -> rusqlite::Result<bool> {
        let Some(mut schedule) = store::one(conn, &run.schedule)? else {
            return Ok(false);
        };
        let waits = schedule.wait_again(run);
        if waits {
            store::write(conn, &schedule)?;
        }
        Ok(waits)
    }

    pub(crate) fn is_first_try_to_reach(&self, schedule: &str) -> bool {
        self.0.tried_to_reach().insert(schedule.to_string())
    }

    pub(crate) async fn waits_for_its_machine(
        &self,
        of: &Schedule,
        why: String,
    ) -> Result<bool, String> {
        let target = of.target.clone();
        let noted = self.act(&of.id, move |_, schedule| {
            if schedule.target != target {
                return (Kept::Untouched, false);
            }
            let noted = schedule.waits_for_its_machine(&why);
            (noted.kept, noted.is_news)
        });
        Ok(noted.await?.is_some_and(|(_, is_news)| is_news))
    }

    pub async fn note(&self, schedule: &str, note: Note) -> Result<(), String> {
        let (id, now) = (schedule.to_string(), note.now);
        let noted = self.act_then(
            schedule,
            move |_, schedule| {
                schedule.note(note.last_check, note.last_run);
                (Kept::Changed, ())
            },
            move |inner| match now {
                Some(Some(now)) => drop(inner.now().insert(id, now)),
                Some(None) => drop(inner.now().remove(&id)),
                None => {}
            },
        );
        noted.await.map(drop)
    }

    pub async fn get(&self, schedule: &str) -> Result<Option<Schedule>, String> {
        let id = schedule.to_string();
        self.0.db.call(move |conn| store::one(conn, &id)).await
    }

    pub async fn finish(
        &self,
        schedule: &str,
        run: &str,
        outcome: Outcome,
    ) -> Result<bool, String> {
        let run = run.to_string();
        let finished = self.act(schedule, move |inner, schedule| {
            let finished = schedule.finish(&run, &outcome, inner.clock.now());
            (finished.kept, finished.is_news)
        });
        Ok(finished.await?.is_some_and(|(_, is_news)| is_news))
    }

    pub(crate) async fn report(&self, schedule: &str, report: Report) -> Result<(), String> {
        let reported = self.act(schedule, move |inner, schedule| {
            (schedule.report(report, inner.clock.now()), ())
        });
        reported.await.map(drop)
    }

    pub async fn pause(&self, schedule: &str, why: &str) -> Result<bool, String> {
        let why = why.to_string();
        let paused = self.act(schedule, move |_, schedule| {
            (Kept::Changed, schedule.pause_for(&why))
        });
        Ok(paused.await?.is_some_and(|(_, is_news)| is_news))
    }

    pub fn changed(&self) -> watch::Receiver<u64> {
        self.0.changes.subscribe()
    }
}
