use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use hub_base::bus::{Bus, Subscription};
use hub_base::clock::{Clock, ManualClock};
use hub_base::paths::PathRules;
use hub_base::store::open_partial;
use hub_base::testing::{App, PASSWORD, part_env};
use hub_base::{BaseHooks, Db, PartEnv};
use hub_machines::MachinesState;
use hub_machines::machines::MachineRow;
use hub_teams::TeamsState;
use jiff::tz::TimeZone;
use serde_json::{Value, json};
use tokio::sync::watch;

use crate::schedule::{Button, InFolder, Target, Work};
use crate::state::NewSchedule;
use crate::testing::{FakeFolders, migrations};
use crate::times::When;
use crate::view::ScheduleView;
use crate::{Deps, Due, Hooks, SchedulesState};

pub(crate) const START: i64 = hub_base::testing::START;
pub(crate) const HOUR: i64 = 3600;
pub(crate) const DAY: i64 = 24 * HOUR;

pub(crate) type Stop = Box<dyn FnOnce() -> Pin<Box<dyn Future<Output = ()> + Send>> + Send>;

pub(crate) struct Rig {
    _dir: tempfile::TempDir,
    _stays_open: watch::Sender<bool>,
    pub env: PartEnv,
    pub clock: Arc<ManualClock>,
    pub app: App,
    pub schedules: SchedulesState,
    pub machines: MachinesState,
    pub teams: TeamsState,
    events: Subscription,
    pub stop: Stop,
}

pub(crate) fn every_day_at_17() -> When {
    When::Cron("0 17 * * *".to_string())
}

pub(crate) fn once_at_17() -> When {
    When::At("2027-01-15T17:00".to_string())
}

pub(crate) fn new(when: When) -> NewSchedule {
    NewSchedule {
        name: "Daily work".to_string(),
        task: "Run the daily-work skill.".to_string(),
        when,
        target: Target {
            machine: "local".to_string(),
            machine_name: "OFFICE-PC".to_string(),
            work: Work::Folder(InFolder {
                cwd: "/srv".to_string(),
                agent_id: "A1".to_string(),
                agent_name: "Work".to_string(),
                model: None,
            }),
        },
        script: None,
        script_minutes: 5,
        counts_from: START,
    }
}

pub(crate) fn row(id: &str, name: &str) -> MachineRow {
    MachineRow {
        id: id.to_string(),
        name: name.to_string(),
        target: format!("me@{name}"),
        host_key_alias: format!("alweice-{id}"),
        remote_hub_id: Some(format!("hub-{id}")),
        dedupe_key: format!("hub-{id}"),
        os: "linux".to_string(),
        created_at: 1,
        trusted_build: None,
    }
}

pub(crate) async fn sign_in(env: &PartEnv, app: &App) -> String {
    let set = |conn: &mut rusqlite::Connection| {
        hub_base::auth::set_password(conn, PASSWORD).unwrap();
        Ok(())
    };
    env.db.call(set).await.unwrap();
    app.sign_in().await
}

impl Rig {
    pub(crate) async fn start() -> Rig {
        Rig::with(FakeFolders::default()).await
    }

    pub(crate) async fn with(folders: FakeFolders) -> Rig {
        let dir = tempfile::tempdir().unwrap();
        let conn = open_partial(dir.path(), &migrations()).unwrap();
        let (mut env, clock) = part_env(dir.path(), None, Db::new(conn), BaseHooks::default());
        let (stays_open, closing) = watch::channel(false);
        env.closing = closing;
        env.config.computer_name = "OFFICE-PC".to_string();
        let deps = Deps {
            folders: Arc::new(folders),
            ..Deps::for_test(&env).await
        };
        let (machines, teams) = (deps.machines.clone(), deps.teams.clone());
        let hooks = Hooks {
            zone: Some(TimeZone::get("Asia/Taipei").unwrap()),
            look_every: Some(Duration::from_millis(10)),
            ..Hooks::default()
        };
        let part = crate::assemble(&env, deps, hooks).await.unwrap();
        let app = App::new(part.router, &env.auth, PathRules::new(crate::rules()), None);
        let mut events = env.bus.subscribe(0, None);
        assert_eq!(events.next().await.unwrap().kind, "hello");
        Rig {
            _dir: dir,
            _stays_open: stays_open,
            env,
            clock,
            app,
            schedules: part.state,
            machines,
            teams,
            events,
            stop: part.stop,
        }
    }

    pub(crate) fn bus(&self) -> &Bus {
        &self.env.bus
    }

    pub(crate) async fn create(&self, when: When) -> String {
        self.schedules.create(new(when)).await.unwrap().id
    }

    pub(crate) async fn due(&self) -> Vec<Due> {
        self.schedules.due(self.clock.now()).await.unwrap()
    }

    pub(crate) async fn waits(&self) -> Vec<(i64, bool)> {
        let due = self.due().await.into_iter();
        due.map(|due| (due.since, due.by_user)).collect()
    }

    pub(crate) async fn press(&self, id: &str, button: Button) -> ScheduleView {
        self.schedules.press(id, button).await.unwrap().unwrap()
    }

    pub(crate) async fn begin(&self, id: &str, run: &str) -> bool {
        let (id, run) = (id.to_string(), run.to_string());
        let schedules = self.schedules.clone();
        let begun = self
            .env
            .db
            .call(move |conn| schedules.begin(conn, &id, &run));
        begun.await.unwrap()
    }

    pub(crate) async fn run(&self, id: &str, run: &str) {
        self.press(id, Button::Run).await;
        assert!(self.begin(id, run).await);
    }

    pub(crate) async fn view(&self, id: &str) -> Option<ScheduleView> {
        let (all, _) = self.schedules.list().await.unwrap();
        all.into_iter().find(|view| view.id == id)
    }

    pub(crate) async fn told(&mut self) -> Vec<(String, Value)> {
        self.bus().publish("test.end", None, json!({}));
        let mut told = Vec::new();
        loop {
            let event = self.events.next().await.unwrap();
            if event.kind == "test.end" {
                return told;
            }
            told.push((event.kind.clone(), event.data.clone()));
        }
    }
}
