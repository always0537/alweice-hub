use axum::body::Body;
use axum::extract::Request;
use hub_base::auth::Auth;
use hub_base::bus::Bus;
use hub_base::clock::ManualClock;
use hub_base::paths::PathRules;
use hub_base::testing::askpass_exe;
use hub_base::{AuthState, BaseHooks, CoreConfig, PartEnv};
use serde_json::json;

use super::*;
use crate::machines::tests::{Harness, harness, row};
use crate::machines::{Reason, forward::is_forwarded};
use crate::state::tests::{answer_of, comes_true, refused, state_with, token_required};
use crate::testing::remote::{Answer, FakeRemote, serve};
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

pub(crate) fn a_service() -> Vec<GivenAccount> {
    let service = json!({
        "service": "tracker",
        "serviceName": "Tracker",
        "account": {"id": "4f0c", "name": "work"},
        "about": "The one of the company",
        "tools": [{"service": "tracker", "name": "find", "title": null, "description": "Finds issues",
                   "inputSchema": {"type": "object"}, "annotations": null}],
        "switches": {"startsOn": true, "agents": {"01AGENT": false}, "projects": {}},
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
fn a_write_that_gets_the_database_too_late_keeps_nothing() {
    let machine = Machine::new();
    let lists = [("one".to_string(), "{}".to_string())];
    let write = |deadline| write_lists(&mut machine.conn(), &lists, deadline);
    assert!(write(Instant::now()).is_err());
    assert_eq!(machine.kept(), 0);
    write(Instant::now() + Duration::from_secs(60)).unwrap();
    assert_eq!(machine.kept(), 1);
}

#[test]
fn an_account_as_json() {
    let account = json!({
        "service": "jira",
        "serviceName": "Jira",
        "account": { "id": "4f0c", "name": "work" },
        "about": "The one of the company",
        "tools": [{ "service": "Jira", "name": "jira_read", "title": null, "description": "",
            "inputSchema": { "type": "object" }, "annotations": null }],
        "switches": { "startsOn": false, "agents": { "01AGENT": true }, "projects": {} },
    });
    let given: GivenAccount = serde_json::from_value(account.clone()).unwrap();
    assert_eq!(given.account.name, "work");
    assert_eq!(serde_json::to_value(&given).unwrap(), account);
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

pub(crate) struct FakeCalls {
    tools: Vec<GivenAccount>,
    answer: Called,
}

impl FakeCalls {
    pub(crate) fn answering(answer: Called) -> FakeCalls {
        let tools = Vec::new();
        FakeCalls { tools, answer }
    }

    pub(crate) fn giving(tools: Vec<GivenAccount>) -> FakeCalls {
        let answer = Called::Ask;
        FakeCalls { tools, answer }
    }
}

#[async_trait::async_trait]
impl ServiceCalls for FakeCalls {
    fn tools(&self, machine: &str) -> Vec<GivenAccount> {
        assert_eq!(machine, "m1");
        self.tools.clone()
    }

    async fn call(
        &self,
        _machine: &str,
        _session: &str,
        _from: &Place,
        _tool: &str,
        _args: Value,
        _approved: Option<Approved>,
    ) -> Called {
        self.answer.clone()
    }

    async fn decide(&self, _: &str, _: &str, _: &Place, _: &str) -> Decision {
        Decision::Unreachable
    }

    fn changed(&self) -> watch::Receiver<u64> {
        watch::channel(0).1
    }
}

async fn a_state() -> (Harness, MachinesState) {
    let h = harness(Vec::new());
    let state = state_with(&h, Arc::default()).await;
    (h, state)
}

fn another_hub() -> Caller {
    Caller::Elsewhere {
        launch: None,
        tools: None,
    }
}

fn is_only_for_this_hub(path: &str) {
    let rules = PathRules::new(crate::rules());
    assert!(!is_forwarded(&rules, path.strip_prefix("/api/").unwrap()));
}

#[tokio::test]
async fn taking_a_list() {
    let (_h, state) = a_state().await;
    let services = a_service();
    let list = serde_json::to_string(&List { services }).unwrap();
    let number = auth::sha256_hex(&list);
    let put = |by: Caller, number: &str, body: &str| {
        let body = Ok(Bytes::from(body.to_string()));
        give(State(state.clone()), by, Path(number.to_string()), body)
    };
    let refusal = answer_of(put(Caller::Here, &number, &list).await).await;
    assert_eq!(refusal, token_required());
    assert!(state.services.list(&number).is_none());

    let taken = put(another_hub(), &number, &list).await;
    assert_eq!(taken.status(), StatusCode::NO_CONTENT);
    assert_eq!(*state.services.list(&number).unwrap(), a_service());

    let message = "The body must be the list its path names.";
    let bad = refused(400, "BAD_REQUEST", message);
    let other = answer_of(put(another_hub(), &number, &format!("{list} ")).await).await;
    assert_eq!(other, bad);
    for other in [
        "",
        "[]",
        "{}",
        r#"{"services":[{}]}"#,
        r#"{"services":[{"tools":[]}]}"#,
    ] {
        let number = auth::sha256_hex(other);
        let answer = answer_of(put(another_hub(), &number, other).await).await;
        assert_eq!(answer, bad, "{other}");
        assert!(state.services.list(&number).is_none(), "{other}");
    }
    let path = format!("{LISTS_PATH}/{number}");
    let limit = PathRules::new(crate::rules()).limit_of_request(&path);
    assert_eq!(limit, 16 * 1024 * 1024);
    is_only_for_this_hub(&path);
}

#[tokio::test]
async fn a_change_is_only_a_hint() {
    let (_h, state) = a_state().await;
    state.services.keep("one".to_string(), a_service());
    let mut changes = state.services.changed();
    let say = |by: Caller, body: &'static str| {
        let body = Ok(Bytes::from_static(body.as_bytes()));
        change(State(state.clone()), by, body)
    };
    let refusal = answer_of(say(Caller::Here, "{}").await).await;
    assert_eq!(refusal, token_required());
    let (status, body) = answer_of(say(another_hub(), "[]").await).await;
    let code = body["error"]["code"].as_str();
    assert_eq!((status, code), (400, Some("BAD_REQUEST")));
    assert!(!changes.has_changed().unwrap());

    for _ in 0..3 {
        let said = say(another_hub(), "{}").await;
        assert_eq!(said.status(), StatusCode::NO_CONTENT);
        assert!(changes.has_changed().unwrap());
        changes.mark_unchanged();
    }
    assert_eq!(*state.services.list("one").unwrap(), a_service());
    is_only_for_this_hub(CHANGES_PATH);
}

#[tokio::test]
async fn only_those_concerned_are_told() {
    let ids = ["with", "without", "old", "offline"];
    let h = harness(ids.map(|id| row(id, 1)).to_vec());
    let state = state_with(&h, Arc::default()).await;
    let mut remotes = Vec::new();
    for id in ids {
        let remote = serve(|_, _| Answer::json(204, "")).await;
        h.connect_to(id, &remote).await;
        remotes.push(remote);
    }
    let start = async |id: &str| {
        let launches = h.machines.launches();
        launches
            .keep(&id.to_string(), Kind::Session, "S1:launch")
            .await;
    };
    for id in ["with", "old", "offline"] {
        start(id).await;
    }
    h.machines
        .set_features_for_test(&"old".to_string(), &["files"]);
    let gone = Reason::Disconnected;
    h.machines.disconnect(&"offline".to_string(), gone).await;

    let (change, changed) = watch::channel(0);
    let telling = state.services.clone();
    let telling = telling.tell_changes(h.machines.clone(), changed, state.closing.clone());
    let telling = tokio::spawn(telling);
    let told = |of: usize| remotes[of].seen_at(CHANGES_PATH);
    change.send_replace(1);
    assert!(comes_true(|| told(0).len() == 1).await);
    let seen = &told(0)[0];
    assert_eq!((seen.method.as_str(), seen.body.as_str()), ("POST", "{}"));
    start("without").await;
    change.send_replace(2);
    assert!(comes_true(|| told(0).len() == 2 && !told(1).is_empty()).await);
    assert_eq!(told(1).len(), 1);
    drop(change);
    telling.await.unwrap();
    let never: fn(&FakeRemote) -> bool = |remote| remote.seen().is_empty();
    assert!(never(&remotes[2]) && never(&remotes[3]));
    assert!(!h.log_text().contains("was not told of a change"));
}
