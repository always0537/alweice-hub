use axum::http::Method;
use hub_base::testing::part_env;
use hub_base::{BaseHooks, Db};
use hub_live::testing::{RUN_STATUS, RUN_TO_NEW, RUN_TO_SESSION};
use hub_machines::hub::{FEATURES, SCHEDULES};
use hub_machines::machines::Route;
use hub_machines::machines::forward::Launching;
use hub_machines::testing::remote::{Answer, FakeRemote, serve};
use hub_machines::testing::rig::{route_to, test_row};
use serde_json::{Value, json};
use ulid::Ulid;

use super::{ActError, NewRun, RunSchedule, RunState, RunStatus, RunTo};
use crate::fake::{HERE, HUB_HERE, HUB_THERE, THERE, World, with};
use crate::remote::{of_run, to_start_run};
use crate::{Deps, Hooks, TeamsState};

const ID: &str = "01KE0000000000000000000001";

fn read(json: &str) -> Value {
    serde_json::from_str(json).unwrap()
}

fn id() -> Ulid {
    Ulid::from_string(ID).unwrap()
}

fn run(to: RunTo) -> NewRun {
    NewRun {
        id: id(),
        schedule: RunSchedule {
            id: "01JSCHEDULE".to_string(),
            name: "Daily work".to_string(),
            machine: "main-pc".to_string(),
        },
        text: "Run the daily-work skill.".to_string(),
        to,
    }
}

fn to_new() -> NewRun {
    run(RunTo::New {
        agent_id: "01JAGENT".to_string(),
        cwd: "/w".to_string(),
        model: None,
    })
}

fn to_session(session: &str) -> NewRun {
    run(RunTo::Session(session.to_string()))
}

fn working() -> RunStatus {
    RunStatus {
        id: ID.to_string(),
        session: "01JSESSION".to_string(),
        state: RunState::Working,
        why: None,
    }
}

struct Remote {
    teams: TeamsState,
    machines: hub_machines::MachinesState,
    _dir: tempfile::TempDir,
}

impl Remote {
    async fn new() -> Remote {
        let dir = tempfile::tempdir().unwrap();
        let migrations = hub_machines::testing::migrations();
        let conn = hub_base::store::open_partial(dir.path(), &migrations).unwrap();
        let (env, _) = part_env(dir.path(), None, Db::new(conn), BaseHooks::default());
        let deps = hub_machines::Deps::for_test(&env);
        let part = hub_machines::assemble(&env, deps, hub_machines::Hooks::default());
        let machines = part.await.unwrap().state;
        let deps = Deps {
            machines: machines.clone(),
        };
        let teams = crate::assemble(&env, deps, Hooks::default()).await;
        Remote {
            teams: teams.unwrap().state,
            machines,
            _dir: dir,
        }
    }

    async fn connect(&self, route: Route, features: &[&str]) {
        let machines = &self.machines.machines;
        machines
            .connect_with_for_test(test_row("b"), route, features)
            .await;
    }

    async fn every_action(&self) -> [Option<ActError>; 3] {
        let acting = self.teams.acting();
        [
            acting.start_run("b", to_new()).await.err(),
            acting.run("b", id()).await.err(),
            acting.forget_run("b", id()).await.err(),
        ]
    }
}

fn of_runs(remote: &FakeRemote) -> Vec<(String, String, String)> {
    let asked = remote.seen().into_iter();
    let of_runs = asked.filter(|seen| seen.path.contains("session-runs"));
    of_runs
        .map(|seen| (seen.method, seen.path, seen.body))
        .collect()
}

#[tokio::test]
async fn a_run_goes_out_as_the_other_hub_reads_it() {
    for (run, example, session) in [
        (to_new(), RUN_TO_NEW, ID),
        (to_session("01JSESSION"), RUN_TO_SESSION, "01JSESSION"),
    ] {
        let asking = to_start_run(&run);
        assert_eq!(asking.session.as_deref(), Some(session));
        assert_eq!(asking.launching, Some(Launching::Start));
        assert_eq!(asking.body, Some(read(example)));
    }
    for (method, body) in [(Method::GET, None), (Method::DELETE, Some(json!({})))] {
        let asking = of_run(id(), method);
        assert_eq!((asking.session, asking.launching), (None, None));
        assert_eq!(asking.body, body);
    }
    for (name, state) in [
        ("working", RunState::Working),
        ("done", RunState::Done),
        ("failed", RunState::Failed),
        ("stopped", RunState::Stopped),
        ("cut_off", RunState::CutOff),
    ] {
        assert_eq!(
            serde_json::from_value::<RunState>(json!(name)).unwrap(),
            state
        );
    }

    let hub = Remote::new().await;
    let remote = serve(|seen, _| match seen.method.as_str() {
        "DELETE" => Answer {
            status: 204,
            headers: Vec::new(),
            body: String::new(),
        },
        _ => Answer::json(200, RUN_STATUS),
    })
    .await;
    hub.connect(route_to(remote.port, &remote.token), FEATURES)
        .await;
    let acting = hub.teams.acting();
    assert_eq!(acting.start_run("b", to_new()).await, Ok(working()));
    assert_eq!(acting.run("b", id()).await, Ok(working()));
    assert_eq!(acting.forget_run("b", id()).await, Ok(()));
    let asked = of_runs(&remote);
    let sent = asked
        .iter()
        .map(|(method, path, _)| (method.as_str(), path.as_str()));
    let one = format!("/api/session-runs/{ID}");
    assert_eq!(
        sent.collect::<Vec<_>>(),
        [
            ("POST", "/api/session-runs"),
            ("GET", &one),
            ("DELETE", &one)
        ]
    );
    assert_eq!(read(&asked[0].2), read(RUN_TO_NEW));

    let world = World::known(&[], &[]).await;
    for (run, example) in [
        (to_new(), RUN_TO_NEW),
        (to_session("01JSESSION"), RUN_TO_SESSION),
    ] {
        world.acting.start_run(HERE, run).await.unwrap();
        assert_eq!(json!(world.here.runs().last()), read(example));
    }
    world.acting.forget_run(HERE, id()).await.unwrap();
    let unknown = ActError::refused("RUN_NOT_FOUND", "Run not found.");
    assert_eq!(world.acting.run(HERE, id()).await, Err(unknown));
}

#[tokio::test]
async fn a_machine_that_takes_no_runs() {
    let hub = Remote::new().await;
    let remote = serve(|_, _| Answer::cut_off()).await;
    let route = || route_to(remote.port, &remote.token);
    let older: Vec<&str> = FEATURES
        .iter()
        .copied()
        .filter(|f| *f != SCHEDULES)
        .collect();
    hub.connect(route(), &older).await;
    let update = ActError::refused("UPDATE_NEEDED", "Update Alweice Hub on box-b first.");
    for refused in hub.every_action().await {
        assert_eq!(refused, Some(update.clone()));
    }
    assert!(of_runs(&remote).is_empty());

    hub.connect(route(), FEATURES).await;
    for refused in hub.every_action().await {
        assert_eq!(refused, Some(ActError::Unknown));
    }
    assert!(!of_runs(&remote).is_empty());

    let hub = Remote::new().await;
    hub.connect(Route::Offline, FEATURES).await;
    let machine = "box-b".to_string();
    for refused in hub.every_action().await {
        let offline = ActError::Offline {
            machine: machine.clone(),
        };
        assert_eq!(refused, Some(offline));
    }
}

#[tokio::test]
async fn an_ended_session_of_a_team_run_elsewhere_gets_no_run() {
    let team = |hub: &str| json!({"hub": hub, "held": false, "elsewhere": []});
    let led_by = |lead: &str| json!({"session": lead, "hub": HUB_THERE, "title": "Ship", "machine": "dev-box"});
    let ended = json!({"state": "ended", "owner": null});
    let ended_with = |id: &str, key: &str, value: Value| {
        let mut view = with(id, ended.clone());
        view[key] = value;
        view
    };
    let views = [
        ended_with("lead", "team", team(HUB_THERE)),
        ended_with("worker", "lead", led_by("lead")),
        with("running", json!({"lead": led_by("lead")})),
        ended_with("ours", "team", team(HUB_HERE)),
        ended_with("worker of ours", "lead", led_by("ours")),
        with("alone", ended.clone()),
    ];
    let world = World::known(&[], &views).await;
    let message = "That session's team is run by another Hub.";
    let refused = ActError::refused("TEAM_RUN_ELSEWHERE", message);
    for session in ["lead", "worker"] {
        let started = world.acting.start_run(THERE, to_session(session)).await;
        assert_eq!(started, Err(refused.clone()), "{session}");
    }
    assert!(world.there.runs().is_empty());
    for session in ["running", "ours", "worker of ours", "alone", "not known"] {
        let started = world.acting.start_run(THERE, to_session(session)).await;
        assert_eq!(started.unwrap().session, session);
    }
}

#[tokio::test]
async fn a_long_text_is_refused_before_it_is_sent() {
    let world = World::known(&[], &[]).await;
    let long = NewRun {
        text: "a".repeat(64 * 1024 + 1),
        ..to_new()
    };
    let refused = world.acting.start_run(THERE, long).await;
    let why = ActError::refused("BAD_REQUEST", "A text can be at most 64 KB.");
    assert_eq!(refused, Err(why));
    assert!(
        world
            .there
            .calls()
            .iter()
            .all(|call| !call.starts_with("start_run"))
    );
}
