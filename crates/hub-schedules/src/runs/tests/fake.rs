use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Mutex;
use std::time::Instant;

use hub_teams::act::{self, RunStatus, RunTo};

use super::*;
use crate::rig::{Rig, every_day_at_17, new};
use crate::schedule::{Button, Work};
use crate::view::ScheduleView;
use crate::{state::NewSchedule, times::When};

const WITHIN: Duration = Duration::from_secs(20);
const SENTINEL: &str = "SENTINEL";

pub(super) struct World {
    pub out_of_quota: HashSet<String>,
    pub updating: bool,
    pub refusals: VecDeque<ActError>,
    pub started: Vec<NewRun>,
    pub records: HashMap<String, RunStatus>,
    pub forgotten: Vec<String>,
}

pub(super) struct Fake {
    world: Mutex<World>,
    news: watch::Sender<u64>,
}

impl Fake {
    fn new() -> Arc<Fake> {
        Arc::new(Fake {
            world: Mutex::new(World {
                out_of_quota: HashSet::new(),
                updating: false,
                refusals: VecDeque::new(),
                started: Vec::new(),
                records: HashMap::new(),
                forgotten: Vec::new(),
            }),
            news: watch::Sender::new(0),
        })
    }

    pub(super) fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().unwrap()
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
    async fn look(&self, target: &Target) -> Here {
        let (agent_id, cwd) = match &target.work {
            Work::Session(_) => ("A2", "/of/the/session"),
            Work::Folder(folder) => (folder.agent_id.as_str(), folder.cwd.as_str()),
        };
        Here {
            agent_id: agent_id.to_string(),
            cwd: cwd.to_string(),
        }
    }

    fn is_out_of_quota(&self, _machine: &str, agent: &str) -> bool {
        self.world().out_of_quota.contains(agent)
    }

    fn is_updating(&self) -> bool {
        self.world().updating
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
            return Err(refused);
        }
        let record = world.records.entry(id.clone()).or_insert(RunStatus {
            id,
            session,
            state: act::RunState::Working,
            why: None,
        });
        Ok(record.clone())
    }

    async fn status(&self, _machine: &str, id: Ulid) -> Result<RunStatus, ActError> {
        let record = self.world().records.get(&id.to_string()).cloned();
        record.ok_or_else(|| ActError::refused("RUN_NOT_FOUND", "Run not found."))
    }

    async fn forget(&self, _machine: &str, id: Ulid) {
        self.world().forgotten.push(id.to_string());
    }

    fn run_news(&self) -> watch::Receiver<u64> {
        self.news.subscribe()
    }
}

pub(super) struct Hub {
    pub rig: Rig,
    pub fake: Arc<Fake>,
    stops: watch::Sender<bool>,
}

pub(super) fn every_minute() -> When {
    When::Cron("* * * * *".to_string())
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
        let hub = Hub {
            rig: Rig::start().await,
            fake: Fake::new(),
            stops: watch::Sender::new(false),
        };
        hub.run();
        hub
    }

    fn run(&self) {
        let schedules = self.rig.schedules.clone();
        let runs = Runs::new(schedules, self.fake.clone(), self.stops.subscribe());
        tokio::spawn(runs.run());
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

    pub(super) async fn kept(&self) -> Vec<Run> {
        let db = self.rig.env.db.clone();
        db.call(|conn| store::all(conn)).await.unwrap()
    }

    pub(super) async fn none_kept(&self) {
        self.until("no run is kept", async || self.kept().await.is_empty())
            .await;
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
