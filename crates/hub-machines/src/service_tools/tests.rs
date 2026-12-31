use axum::body::Body;
use axum::extract::Request;
use hub_base::auth::Auth;
use hub_base::bus::Bus;
use hub_base::clock::ManualClock;
use hub_base::testing::askpass_exe;
use hub_base::{AuthState, BaseHooks, CoreConfig, PartEnv};

use super::*;
use crate::{Deps, Hooks};

#[test]
fn the_lists_used_last_are_kept() {
    let dir = tempfile::tempdir().unwrap();
    let tools = ServiceTools::new(Log::new(dir.path()));
    let has = |n: usize| tools.list(&n.to_string()).is_some();
    for n in 0..KEPT {
        tools.keep(n.to_string(), Vec::new());
    }
    assert!(has(0));
    tools.keep("1".to_string(), Vec::new());
    tools.keep("new".to_string(), Vec::new());
    assert!(!has(2));
    for n in (0..KEPT).filter(|n| *n != 2) {
        assert!(has(n), "{n}");
    }
    assert!(tools.list("new").is_some());
}

struct Machine {
    dir: tempfile::TempDir,
}

impl Machine {
    fn new() -> Machine {
        Machine {
            dir: tempfile::tempdir().unwrap(),
        }
    }

    fn conn(&self) -> Connection {
        crate::store::open(self.dir.path()).unwrap()
    }

    fn kept(&self) -> i64 {
        let count = "SELECT COUNT(*) FROM service_lists";
        self.conn().query_row(count, [], |r| r.get(0)).unwrap()
    }

    async fn started(&self) -> MachinesState {
        let config = CoreConfig {
            home: None,
            data_dir: self.dir.path().to_path_buf(),
            clock: Arc::new(ManualClock::new(0)),
            token: "a token".to_string(),
            proxy_origins: Vec::new(),
            askpass_exe: askpass_exe(),
            computer_name: "TEST-PC".to_string(),
            search_path: None,
        };
        let (db, log) = (Db::new(self.conn()), Log::new(self.dir.path()));
        let hooks = BaseHooks::default();
        let auth = AuthState::new(0, config.clone(), db.clone(), log.clone(), hooks.clone());
        let env = PartEnv {
            clock: config.clock.clone(),
            config,
            db,
            log,
            bus: Arc::new(Bus::new()),
            closing: watch::channel(false).1,
            stop_requested: Arc::new(watch::channel(None).0),
            auth,
            hooks,
        };
        let deps = Deps::for_test(&env);
        crate::assemble(&env, deps, Hooks::default())
            .await
            .unwrap()
            .state
    }
}

async fn stop(state: &MachinesState, body: &'static str) {
    let mut request = Request::new(Body::from(body));
    request.extensions_mut().insert(Auth::Bearer);
    let answer = crate::hub::stop(State(state.clone()), request).await;
    assert_eq!(answer.status(), StatusCode::ACCEPTED);
    assert!(state.stop_requested.borrow().is_some());
}

fn a_service() -> Vec<GivenService> {
    let service = serde_json::json!({
        "tools": [{"service": "tracker", "name": "find", "title": null, "description": "Finds issues",
                   "inputSchema": {"type": "object"}, "annotations": null}],
        "switches": {"off": ["01AGENT"], "projects": {}},
    });
    vec![serde_json::from_value(service).unwrap()]
}

#[tokio::test]
async fn the_lists_outlive_a_restart() {
    for (body, kept) in [(r#"{"reason":"update"}"#, 2), ("{}", 0)] {
        let machine = Machine::new();
        let state = machine.started().await;
        state.services.keep("one".to_string(), a_service());
        state.services.keep("two".to_string(), Vec::new());
        stop(&state, body).await;
        assert_eq!(machine.kept(), kept, "{body}");

        let services = machine.started().await.services;
        assert_eq!(machine.kept(), 0);
        let list = |number: &str| services.list(number).map(|list| list.to_vec());
        let is_kept = kept > 0;
        assert_eq!(list("one"), is_kept.then(a_service));
        assert_eq!(list("two"), is_kept.then(Vec::new));
    }
}

#[tokio::test]
async fn the_lists_are_back_before_any_session() {
    let machine = Machine::new();
    let body = serde_json::to_string(&List {
        services: a_service(),
    });
    let insert = "INSERT INTO service_lists (sha256, body) VALUES ('one', ?1)";
    machine.conn().execute(insert, [body.unwrap()]).unwrap();
    let state = machine.started().await;
    assert_eq!(*state.services.list("one").unwrap(), a_service());
}

#[tokio::test]
async fn a_busy_database_does_not_hold_up_the_stop() {
    let machine = Machine::new();
    let state = machine.started().await;
    state.services.keep("one".to_string(), a_service());
    let locked = machine.conn();
    locked.execute_batch("BEGIN IMMEDIATE").unwrap();
    let began = Instant::now();
    stop(&state, r#"{"reason":"restart"}"#).await;
    assert!(began.elapsed() < Duration::from_secs(2));
    locked.execute_batch("COMMIT").unwrap();
    assert_eq!(machine.kept(), 0);
    let log = std::fs::read_to_string(Log::new(machine.dir.path()).path()).unwrap();
    assert!(
        log.contains("will come back without the services' tools"),
        "{log}"
    );
}

#[test]
fn a_session_of_another_hub_gets_none() {
    let dir = tempfile::tempdir().unwrap();
    let log = Log::new(dir.path());
    let tools = ServiceTools::new(log.clone());
    let logged = || std::fs::read_to_string(log.path()).unwrap_or_default();
    tools.keep("one".to_string(), a_service());
    assert_eq!(*tools.given("s1", None), []);
    assert_eq!(*tools.given("s1", Some("one")), a_service());
    assert_eq!(logged(), "");

    assert_eq!(*tools.given("s1", Some("two")), []);
    let line = "Session s1 starts without the tools of the services: the list two the Hub that \
                starts it gave is not known";
    assert_eq!(logged().matches(line).count(), 1);
}
