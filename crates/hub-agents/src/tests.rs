use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::State;
use axum::response::Response;
use hub_agent_base::quota::{BoxFuture, QuotaReader};
use hub_agent_base::registry;
use hub_agent_base::session::{AgentCtx, SessionDriver, UNSUPPORTED};
use hub_agent_base::sign_in::{SignInError, SignInIo};
use hub_agent_base::{AgentEnv, AgentKind, Kinds, Status};
use hub_base::bus::Bus;
use hub_base::clock::SystemClock;
use hub_base::log::Log;
use hub_base::testing::while_writing;
use hub_base::{AuthState, BaseHooks, CoreConfig, Db, PartEnv};
use hub_platform::testing::write_fake_cli;
use serde_json::{Value, json};
use tokio::sync::watch;

use super::{AgentsState, Deps, email_within};

struct Fake {
    slow: bool,
}

impl AgentKind for Fake {
    fn kind(&self) -> &'static str {
        if self.slow { "slow" } else { "quick" }
    }
    fn kind_name(&self) -> &'static str {
        "Fake"
    }
    fn executable(&self) -> &'static str {
        "fake"
    }
    fn custom_dir(&self) -> Option<&'static str> {
        None
    }
    fn default_dir(&self, home: &Path) -> PathBuf {
        home.join(".fake")
    }
    fn prompt_file(&self) -> hub_agent_base::PromptFile {
        hub_agent_base::PromptFile {
            name: "PROMPT.md",
            instead: None,
            max_bytes: None,
        }
    }
    fn variables_file(&self) -> Option<hub_agent_base::VariablesFile> {
        None
    }
    fn candidate_dirs(&self, _home: &Path) -> Vec<PathBuf> {
        Vec::new()
    }
    fn signed_in(&self, _env: &AgentEnv, _dir: Option<&Path>) -> bool {
        true
    }
    fn hint(&self, _status: Status, _dir_path: &Path, _is_default: bool) -> Option<String> {
        None
    }
    fn sessions(&self) -> &dyn SessionDriver {
        &UNSUPPORTED
    }
    fn plugins(&self) -> &dyn hub_agent_base::plugins::PluginDriver {
        &hub_agent_base::plugins::UNSUPPORTED
    }
    fn quota(&self) -> Option<&dyn QuotaReader> {
        None
    }
    fn account_email<'a>(&'a self, _ctx: AgentCtx<'a>) -> BoxFuture<'a, Option<String>> {
        if self.slow {
            Box::pin(std::future::pending())
        } else {
            Box::pin(async { Some("a@example.com".to_string()) })
        }
    }
    fn sign_in<'a>(
        &'a self,
        _ctx: AgentCtx<'a>,
        _io: SignInIo,
    ) -> BoxFuture<'a, Result<(), SignInError>> {
        Box::pin(async { Err(SignInError::Start) })
    }
}

#[tokio::test(start_paused = true)]
async fn email_gives_up_after_the_limit() {
    let env = AgentEnv {
        home: PathBuf::from("/nowhere"),
        search_path: None,
    };
    let ctx = AgentCtx {
        env: &env,
        dir: None,
    };
    let limit = Duration::from_millis(50);
    assert_eq!(email_within(&Fake { slow: true }, ctx, limit).await, None);
    assert_eq!(
        email_within(&Fake { slow: false }, ctx, limit).await,
        Some("a@example.com".to_string())
    );
}

struct Machine {
    dir: tempfile::TempDir,
}

impl Machine {
    fn new() -> Machine {
        let dir = tempfile::tempdir().unwrap();
        for folder in ["data", "bin", "home/.claude", "home/.claude-person"] {
            fs::create_dir_all(dir.path().join(folder)).unwrap();
        }
        write_fake_cli(&dir.path().join("bin"), "claude", "2.1.337 (Claude Code)").unwrap();
        Machine { dir }
    }

    fn home(&self) -> PathBuf {
        self.dir.path().join("home")
    }

    fn log(&self) -> Log {
        Log::new(&self.dir.path().join("data"))
    }

    async fn start(&self) -> AgentsState {
        self.start_with(Some(self.home())).await
    }

    async fn start_with(&self, home: Option<PathBuf>) -> AgentsState {
        let data_dir = self.dir.path().join("data");
        let migrations = crate::testing::migrations();
        let db = Db::new(hub_base::store::open_partial(&data_dir, &migrations).unwrap());
        let config = CoreConfig {
            home,
            data_dir,
            clock: Arc::new(SystemClock),
            token: "test-token".to_string(),
            proxy_origins: Vec::new(),
            askpass_exe: PathBuf::new(),
            computer_name: "TEST-PC".to_string(),
            search_path: Some(self.dir.path().join("bin").into_os_string()),
        };
        let hooks = BaseHooks::default();
        let auth = AuthState::new(0, config.clone(), db.clone(), self.log(), hooks.clone());
        let env = PartEnv {
            clock: config.clock.clone(),
            config,
            db,
            log: self.log(),
            bus: Arc::new(Bus::new()),
            closing: watch::channel(false).1,
            stop_requested: Arc::new(watch::channel(None).0),
            auth,
            hooks,
        };
        let deps = Deps {
            kinds: Kinds::new(hub_agent::adapters::ALL),
            ..Deps::for_test(&env)
        };
        crate::assemble(&env, deps, ()).await.unwrap().state
    }
}

async fn read(response: Response) -> (u16, Value) {
    let status = response.status().as_u16();
    let body = axum::body::to_bytes(response.into_body(), usize::MAX);
    (
        status,
        serde_json::from_slice(&body.await.unwrap()).unwrap(),
    )
}

async fn add(state: &AgentsState, dir: Option<&str>, name: &str) -> (u16, Value) {
    let body = json!({ "kind": "claude", "dir": dir, "name": name }).to_string();
    read(crate::add(State(state.clone()), Ok(Bytes::from(body))).await).await
}

async fn added(state: &AgentsState, dir: Option<&str>, name: &str) -> Value {
    let (status, agent) = add(state, dir, name).await;
    assert_eq!(status, 201, "{agent}");
    agent["id"].clone()
}

async fn list(state: &AgentsState) -> Value {
    let (status, listed) = read(crate::list(State(state.clone())).await).await;
    assert_eq!(status, 200, "{listed}");
    listed
}

async fn default_id(state: &AgentsState) -> Value {
    list(state).await["defaultAgentId"].clone()
}

async fn set_default(state: &AgentsState, body: impl ToString) -> (u16, Value) {
    let body = Bytes::from(body.to_string());
    read(crate::set_default(State(state.clone()), Ok(body)).await).await
}

async fn account(state: &AgentsState, id: &Value) -> (u16, Value) {
    let id = axum::extract::Path(id.as_str().unwrap().to_string());
    read(crate::account(State(state.clone()), id).await).await
}

#[tokio::test]
async fn agents_survive_a_restart() {
    let machine = Machine::new();
    let state = machine.start().await;
    added(&state, None, "work").await;
    added(&state, Some("~/.claude-person"), "person").await;
    drop(state);
    let agents = list(&machine.start().await).await["agents"].clone();
    let names: Vec<&Value> = agents
        .as_array()
        .unwrap()
        .iter()
        .map(|a| &a["name"])
        .collect();
    assert_eq!(names, ["person", "work"]);
}

#[tokio::test]
async fn without_a_home_folder_only_the_agent_routes_fail() {
    let machine = Machine::new();
    let state = machine.start_with(None).await;
    let at = || State(state.clone());
    let id = json!("x");
    for (status, body) in [
        read(crate::list(at()).await).await,
        read(crate::scan(at()).await).await,
        account(&state, &id).await,
        add(&state, None, "x").await,
    ] {
        assert_eq!(status, 500, "{body}");
        assert_eq!(body["error"]["code"], "INTERNAL");
    }
    assert_eq!(read(crate::kinds(at()).await).await.0, 200);
    let log = fs::read_to_string(machine.log().path()).unwrap();
    assert!(log.contains("Cannot find the home folder."), "{log}");
}

#[tokio::test]
async fn default_agent_is_set_cleared_and_survives_a_restart() {
    let machine = Machine::new();
    let state = machine.start().await;
    let a = added(&state, None, "work").await;
    let b = added(&state, Some("~/.claude-person"), "person").await;
    assert_eq!(default_id(&state).await, Value::Null);

    for id in [&a, &b] {
        let answer = set_default(&state, json!({ "id": id })).await;
        assert_eq!(answer, (200, json!({ "defaultAgentId": id })));
        assert_eq!(default_id(&state).await, *id);
    }
    drop(state);
    let state = machine.start().await;
    assert_eq!(default_id(&state).await, b);

    assert_eq!(set_default(&state, json!({ "id": null })).await.0, 200);
    assert_eq!(default_id(&state).await, Value::Null);

    let (status, body) = set_default(&state, json!({ "id": "nope" })).await;
    assert_eq!(status, 404);
    assert_eq!(body["error"]["code"], "NOT_FOUND");
    assert_eq!(body["error"]["message"], "Agent not found.");
    assert_eq!(default_id(&state).await, Value::Null);
    for body in ["{}", r#"{"id": 3}"#, "[]", "x"] {
        assert_eq!(set_default(&state, body).await.0, 400, "{body}");
    }
}

#[tokio::test]
async fn account_email_is_read_on_each_request() {
    let machine = Machine::new();
    let state = machine.start().await;
    let file = machine.home().join(".claude.json");
    let id = added(&state, None, "work").await;
    for email in ["a@example.com", "c@example.com"] {
        let signed_in = json!({ "oauthAccount": { "emailAddress": email } });
        fs::write(&file, signed_in.to_string()).unwrap();
        let answer = account(&state, &id).await;
        assert_eq!(answer, (200, json!({ "email": email })));
    }
    fs::write(&file, r#"{"numStartups":3}"#).unwrap();
    let answer = account(&state, &id).await;
    assert_eq!(answer, (200, json!({ "email": null })));
}

#[tokio::test]
async fn an_agent_is_added_and_renamed_while_another_connection_writes() {
    let machine = Machine::new();
    let state = machine.start().await;
    let data_dir = machine.dir.path().join("data");
    let id = while_writing(&data_dir, added(&state, None, "Work")).await;

    let path = axum::extract::Path(id.as_str().unwrap().to_string());
    let name = Ok(Bytes::from(r#"{"name": "Home"}"#));
    let renamed = crate::rename(State(state.clone()), path, name);
    let (status, agent) = read(while_writing(&data_dir, renamed).await).await;
    assert_eq!((status, &agent["name"]), (200, &json!("Home")), "{agent}");
    assert_eq!(list(&state).await["agents"][0]["name"], "Home");
}

#[tokio::test]
async fn removing_the_default_agent_leaves_no_default() {
    let machine = Machine::new();
    let state = machine.start().await;
    let id = added(&state, None, "work").await;
    let answer = set_default(&state, json!({ "id": id })).await;
    assert_eq!(answer, (200, json!({ "defaultAgentId": id })));
    let gone = id.as_str().unwrap().to_string();
    let removed = state.with_db("remove", move |c| registry::remove(c, &gone));
    removed.await.unwrap();
    let listed = list(&state).await;
    assert_eq!(listed, json!({ "agents": [], "defaultAgentId": null }));
}
