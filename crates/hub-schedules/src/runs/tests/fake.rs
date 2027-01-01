use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, Weak};
use std::time::Instant;

use hub_teams::act::{self, RunStatus, RunTo};
use hub_teams::acting::Place;

use super::team::Team;
use super::*;
use crate::rig::{Rig, every_day_at_17, new};
use crate::schedule::{Button, LastCheck, Work};
use crate::scripts::{ScriptAnswer, ScriptRequest};
use crate::view::ScheduleView;
use crate::{state::NewSchedule, times::When};

const WITHIN: Duration = Duration::from_secs(20);
const SENTINEL: &str = "SENTINEL";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Arrives {
    Yes,
    No,
}

pub(super) struct World {
    pub out_of_quota: HashMap<String, i64>,
    pub updating: bool,
    pub lost_start: Option<Arrives>,
    pub is_out_of_reach: bool,
    pub sights: HashMap<String, Look>,
    pub told: Vec<String>,
    pub looks: usize,
    pub scripts: VecDeque<Result<ScriptAnswer, ActError>>,
    pub asked: Vec<ScriptRequest>,
    pub refusals: VecDeque<ActError>,
    pub started: Vec<NewRun>,
    pub records: HashMap<String, RunStatus>,
    pub forgotten: Vec<String>,
    pub teams: HashMap<String, Team>,
    pub teams_read: usize,
    pub ended: Vec<String>,
}

pub(super) struct Fake {
    world: Mutex<World>,
    news: watch::Sender<u64>,
    changes: watch::Sender<u64>,
}

impl Fake {
    fn new() -> Arc<Fake> {
        Arc::new(Fake {
            world: Mutex::new(World {
                out_of_quota: HashMap::new(),
                updating: false,
                lost_start: None,
                is_out_of_reach: false,
                sights: HashMap::new(),
                told: Vec::new(),
                looks: 0,
                scripts: VecDeque::new(),
                asked: Vec::new(),
                refusals: VecDeque::new(),
                started: Vec::new(),
                records: HashMap::new(),
                forgotten: Vec::new(),
                teams: HashMap::new(),
                teams_read: 0,
                ended: Vec::new(),
            }),
            news: watch::Sender::new(0),
            changes: watch::Sender::new(0),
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

    pub(super) fn team_is(&self, lead: &str, team: Team) {
        self.world().teams.insert(lead.to_string(), team);
        self.changes.send_modify(|changes| *changes += 1);
    }

    pub(super) fn lets_go(&self) {
        let mut world = self.world();
        world.out_of_quota.clear();
        world.updating = false;
    }

    pub(super) fn ends(&self, run: &NewRun, state: act::RunState, why: Option<&str>) {
        let mut world = self.world();
        let record = world.records.get_mut(&run.id.to_string()).unwrap();
        record.state = state;
        record.why = why.map(str::to_string);
        drop(world);
        self.news.send_modify(|news| *news += 1);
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

    fn is_known(&self, machine: &str) -> bool {
        !matches!(self.world().sights.get(machine), Some(Look::Gone(_)))
    }

    fn tell(&self, schedule: &str, _name: &str) {
        self.world().told.push(schedule.to_string());
    }

    fn out_of_quota_until(&self, _machine: &str, agent: &str) -> Option<i64> {
        self.world().out_of_quota.get(agent).copied()
    }

    fn is_updating(&self, _machine: &str) -> bool {
        self.world().updating
    }

    async fn script(&self, _machine: &str, ask: ScriptRequest) -> Result<ScriptAnswer, ActError> {
        self.world().asked.push(ask);
        loop {
            let answer = self.world().scripts.pop_front();
            if let Some(answer) = answer {
                return answer;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    }

    async fn start(&self, _machine: &str, run: NewRun) -> Result<RunStatus, ActError> {
        let mut world = self.world();
        let id = run.id.to_string();
        let session = match &run.to {
            RunTo::Session(session) => session.clone(),
            RunTo::New { .. } => format!("S-{id}"),
        };
        world.started.push(run);
        if let Some(refused) = world.refusals.pop_front() {
            match &refused {
                ActError::Refused { code, .. } if code == "QUOTA_PAUSED" => {
                    world.out_of_quota.insert("A1".to_string(), i64::MAX);
                }
                ActError::Refused { code, .. } if code == "HUB_UPDATING" => world.updating = true,
                _ => {}
            }
            return Err(refused);
        }
        if world.lost_start == Some(Arrives::No) {
            return Err(ActError::Unknown);
        }
        let is_lost = world.lost_start.is_some();
        let record = world.records.entry(id.clone()).or_insert(RunStatus {
            id,
            session,
            state: act::RunState::Working,
            why: None,
        });
        match is_lost {
            true => Err(ActError::Unknown),
            false => Ok(record.clone()),
        }
    }

    async fn status(&self, _machine: &str, id: Ulid) -> Result<RunStatus, ActError> {
        if self.world().is_out_of_reach {
            let machine = "OFFICE-PC".to_string();
            return Err(ActError::Offline { machine });
        }
        let record = self.world().records.get(&id.to_string()).cloned();
        record.ok_or_else(|| ActError::refused("RUN_NOT_FOUND", "Run not found."))
    }

    async fn forget(&self, _machine: &str, id: Ulid) {
        self.world().forgotten.push(id.to_string());
    }

    async fn team(&self, lead: &Place) -> Option<Team> {
        let mut world = self.world();
        world.teams_read += 1;
        if world.is_out_of_reach || matches!(world.sights.get(&lead.machine), Some(Look::Gone(_))) {
            return None;
        }
        let team = world.teams.get(&lead.session).cloned();
        Some(team.unwrap_or_default())
    }

    async fn end(&self, session: &Place) -> Result<(), ActError> {
        self.world().ended.push(session.session.clone());
        Ok(())
    }

    fn team_changes(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }

    fn run_news(&self) -> watch::Receiver<u64> {
        self.news.subscribe()
    }
}

pub(super) struct Hub {
    pub rig: Rig,
    pub fake: Arc<Fake>,
    stops: watch::Sender<bool>,
    runs: Weak<Runs>,
    pub look_every: Option<Duration>,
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

impl Hub {
    pub(super) async fn start() -> Hub {
        let mut hub = Hub {
            rig: Rig::start().await,
            fake: Fake::new(),
            stops: watch::Sender::new(false),
            runs: Weak::new(),
            look_every: None,
        };
        hub.run();
        hub
    }

    fn run(&mut self) {
        let schedules = self.rig.schedules.clone();
        let mut runs = Runs::new(schedules, self.fake.clone(), self.stops.subscribe());
        if let Some(every) = self.look_every {
            Arc::get_mut(&mut runs).unwrap().look_every = every;
        }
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
            let find = || {
                let world = self.fake.world();
                world.started.iter().find(|run| run.to == to).cloned()
            };
            self.until("the sentinel starts", async || find().is_some())
                .await;
            let run = find().unwrap();
            self.fake.ends(&run, act::RunState::Done, None);
            self.last_run_is(&id, RunState::Done).await;
            assert!(self.rig.schedules.delete(&id).await.unwrap());
            self.fake.world().started.retain(|run| run.to != to);
        }
    }
}
