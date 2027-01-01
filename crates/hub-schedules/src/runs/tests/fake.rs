use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, Weak};
use std::time::Instant;

use hub_teams::act::{RunTo, StartedRun};

use super::outside::Away;
use super::*;
use crate::rig::{Rig, every_day_at_17, new};
use crate::schedule::{Button, LastCheck, Work};
use crate::scripts::{ScriptAnswer, ScriptRequest};
use crate::view::ScheduleView;
use crate::{state::NewSchedule, times::When};

const WITHIN: Duration = Duration::from_secs(20);
const SENTINEL: &str = "SENTINEL";

pub(super) struct World {
    pub out_of_quota: HashMap<String, i64>,
    pub updating: bool,
    pub lost_start: bool,
    pub sights: HashMap<String, Look>,
    pub told: Vec<String>,
    pub told_to_wait_for: Vec<String>,
    pub reached: Vec<String>,
    pub still_reaching: bool,
    pub comes_back: bool,
    pub goes_away: bool,
    pub looks: usize,
    pub scripts: VecDeque<Result<ScriptAnswer, ActError>>,
    pub asked: Vec<ScriptRequest>,
    pub refusals: VecDeque<ActError>,
    pub started: Vec<NewRun>,
}

pub(super) struct Fake {
    world: Mutex<World>,
}

impl Fake {
    fn new() -> Arc<Fake> {
        Arc::new(Fake {
            world: Mutex::new(World {
                out_of_quota: HashMap::new(),
                updating: false,
                lost_start: false,
                sights: HashMap::new(),
                told: Vec::new(),
                told_to_wait_for: Vec::new(),
                reached: Vec::new(),
                still_reaching: false,
                comes_back: false,
                goes_away: false,
                looks: 0,
                scripts: VecDeque::new(),
                asked: Vec::new(),
                refusals: VecDeque::new(),
                started: Vec::new(),
            }),
        })
    }

    pub(super) fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().unwrap()
    }

    pub(super) fn script_says(&self, answer: ScriptAnswer) {
        self.world().scripts.push_back(Ok(answer));
    }

    pub(super) fn refuses(&self, code: &str) {
        let refused = ActError::refused(code, "It was refused.");
        self.world().refusals.push_back(refused);
    }

    pub(super) fn lets_go(&self) {
        let mut world = self.world();
        world.out_of_quota.clear();
        world.updating = false;
    }
}

pub(super) fn box_offline() -> Look {
    Look::Offline(Away {
        machine: "box".to_string(),
        runs_another_version: false,
    })
}

pub(super) fn offline() -> ActError {
    ActError::Offline {
        machine: "box".to_string(),
    }
}

impl World {
    fn note_answer(&mut self, machine: &str, why: &ActError) {
        if self.goes_away && *why == offline() {
            self.sights.insert(machine.to_string(), box_offline());
        }
    }
}

#[async_trait]
impl Outside for Fake {
    async fn look(&self, target: &Target) -> Look {
        let mut world = self.world();
        world.looks += 1;
        if let Some(sight) = world.sights.get(&target.machine) {
            return sight.clone();
        }
        let (agent_id, cwd) = match &target.work {
            Work::Session(_) => ("A2", "/of/the/session"),
            Work::Folder(folder) => (folder.agent_id.as_str(), folder.cwd.as_str()),
        };
        Look::Here(Here {
            agent_id: agent_id.to_string(),
            cwd: cwd.to_string(),
        })
    }

    async fn is_read(&self, machine: &str) {
        while self.world().sights.get(machine) == Some(&Look::NotReadYet) {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    }

    async fn reach(&self, machine: &str) {
        self.world().reached.push(machine.to_string());
        while self.world().still_reaching {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        let mut world = self.world();
        if world.comes_back {
            world.sights.remove(machine);
        }
    }

    fn tell(&self, schedule: &str, _name: &str, waits_for: Option<&str>) {
        let mut world = self.world();
        world.told.push(schedule.to_string());
        let waits_for = waits_for.map(str::to_string);
        world.told_to_wait_for.extend(waits_for);
    }

    fn out_of_quota_until(&self, _machine: &str, agent: &str) -> Option<i64> {
        self.world().out_of_quota.get(agent).copied()
    }

    fn is_updating(&self) -> bool {
        self.world().updating
    }

    async fn script(&self, machine: &str, ask: ScriptRequest) -> Result<ScriptAnswer, ActError> {
        self.world().asked.push(ask);
        loop {
            let answer = self.world().scripts.pop_front();
            if let Some(answer) = answer {
                if let Err(why) = &answer {
                    self.world().note_answer(machine, why);
                }
                return answer;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    }

    async fn start(&self, machine: &str, run: NewRun) -> Result<StartedRun, ActError> {
        let mut world = self.world();
        let id = run.id.to_string();
        let session = match &run.to {
            RunTo::Session(session) => session.clone(),
            RunTo::New { .. } => format!("S-{id}"),
        };
        world.started.push(run);
        if let Some(refused) = world.refusals.pop_front() {
            world.note_answer(machine, &refused);
            match &refused {
                ActError::Refused { code, .. } if code == "QUOTA_PAUSED" => {
                    world.out_of_quota.insert("A1".to_string(), i64::MAX);
                }
                ActError::Refused { code, .. } if code == "HUB_UPDATING" => world.updating = true,
                _ => {}
            }
            return Err(refused);
        }
        if world.lost_start {
            return Err(ActError::Unknown);
        }
        Ok(StartedRun { id, session })
    }
}

pub(super) struct Hub {
    pub rig: Rig,
    pub fake: Arc<Fake>,
    stops: watch::Sender<bool>,
    runs: Weak<Runs>,
}

pub(super) fn every_minute() -> When {
    When::Cron("* * * * *".to_string())
}

pub(super) fn on_the_box(schedule: NewSchedule) -> NewSchedule {
    NewSchedule {
        target: Target {
            machine: "m1".to_string(),
            machine_name: "box".to_string(),
            ..schedule.target.clone()
        },
        ..schedule
    }
}

pub(super) fn in_session(session: &str) -> NewSchedule {
    let schedule = new(every_day_at_17());
    NewSchedule {
        target: Target {
            work: Work::Session(session.to_string()),
            ..schedule.target.clone()
        },
        ..schedule
    }
}

pub(super) fn every_minute_in_session(session: &str) -> NewSchedule {
    NewSchedule {
        when: every_minute(),
        ..in_session(session)
    }
}

impl Hub {
    pub(super) async fn start() -> Hub {
        let mut hub = Hub {
            rig: Rig::start().await,
            fake: Fake::new(),
            stops: watch::Sender::new(false),
            runs: Weak::new(),
        };
        hub.run();
        hub
    }

    fn run(&mut self) {
        let schedules = self.rig.schedules.clone();
        let runs = Runs::new(schedules, self.fake.clone(), self.stops.subscribe());
        self.runs = Arc::downgrade(&runs);
        tokio::spawn(runs.run());
    }

    pub(super) async fn restart(&mut self) {
        self.stops.send_replace(true);
        let has_stopped = async || self.runs.strong_count() == 0;
        self.until("the runs stop", has_stopped).await;
        self.stops = watch::Sender::new(false);
        self.run();
    }

    pub(super) async fn until(&self, what: &str, holds: impl AsyncFn() -> bool) {
        let deadline = Instant::now() + WITHIN;
        while !holds().await {
            assert!(Instant::now() < deadline, "never: {what}");
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    }

    pub(super) async fn create(&self, schedule: NewSchedule) -> String {
        self.rig.schedules.create(schedule).await.unwrap().id
    }

    pub(super) async fn run_now(&self, id: &str) {
        self.rig.press(id, Button::Run).await;
    }

    pub(super) async fn started(&self, count: usize) -> NewRun {
        let started = async || self.fake.world().started.len() >= count;
        self.until(&format!("{count} starts"), started).await;
        let world = self.fake.world();
        assert_eq!(world.started.len(), count);
        world.started[count - 1].clone()
    }

    pub(super) async fn view(&self, id: &str) -> ScheduleView {
        self.rig.view(id).await.unwrap()
    }

    pub(super) async fn now_is(&self, id: &str, now: Option<Now>) {
        let holds = async || self.view(id).await.now == now;
        self.until(&format!("now is {now:?}"), holds).await;
    }

    pub(super) async fn last_run_is(&self, id: &str, state: RunState) -> LastRun {
        let last = async || {
            let schedule = self.rig.schedules.get(id).await.unwrap()?;
            schedule.last_run().cloned()
        };
        let holds = async || last().await.is_some_and(|last| last.state == state);
        self.until(&format!("the last run is {state:?}"), holds)
            .await;
        last().await.unwrap()
    }

    pub(super) async fn last_run_of(&self, id: &str, run: &NewRun) -> LastRun {
        let last = async || {
            let schedule = self.rig.schedules.get(id).await.unwrap().unwrap();
            schedule.last_run().cloned()
        };
        let run = run.id.to_string();
        let holds = async || {
            last()
                .await
                .is_some_and(|last| last.run.as_ref() == Some(&run))
        };
        self.until("the run is shown", holds).await;
        last().await.unwrap()
    }

    pub(super) async fn last_check_is(&self, id: &str, state: CheckState) -> LastCheck {
        let last = async || self.view(id).await.last_check;
        let holds = async || last().await.is_some_and(|last| last.state == state);
        self.until(&format!("the last check is {state:?}"), holds)
            .await;
        last().await.unwrap()
    }

    pub(super) async fn kept(&self) -> Vec<Run> {
        let db = self.rig.env.db.clone();
        db.call(|conn| store::all(conn)).await.unwrap()
    }

    pub(super) async fn none_kept(&self) {
        self.until("no run is kept", async || self.kept().await.is_empty())
            .await;
    }

    pub(super) async fn is_looked_at_again(&self) {
        let before = self.fake.world().looks;
        let again = async || self.fake.world().looks > before + 2;
        self.until("it is looked at again", again).await;
    }

    pub(super) async fn others_had_their_turn(&self) {
        for _ in 0..2 {
            let id = self.create(in_session(SENTINEL)).await;
            self.run_now(&id).await;
            let to = RunTo::Session(SENTINEL.to_string());
            self.last_run_is(&id, RunState::Started).await;
            assert!(self.rig.schedules.delete(&id).await.unwrap());
            self.fake.world().started.retain(|run| run.to != to);
        }
    }
}
