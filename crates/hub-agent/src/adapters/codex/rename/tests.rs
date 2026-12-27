//! Renaming a Codex conversation that is not running, against fake `codex` CLIs answering as
//! Codex 0.149.1 did (`tests/fixtures/codex/name_set.jsonl`).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hub_agent_base::session::{AgentCtx, DriverError, Renamed, SessionDriver};
use hub_agent_base::{AgentEnv, AgentKind};
use hub_platform::testing::{CliScript, read_recording, write_recording_cli};
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::adapters::codex::Codex;
use crate::adapters::codex::sessions::CODEX_SESSIONS;

const ID: &str = "01a27251-d0e2-7ba0-9cac-4bd786bbe1e3";

fn fixture(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/codex")
        .join(name);
    std::fs::read_to_string(path).unwrap()
}

/// A response line to the request read, without `jsonrpc` as Codex writes it.
fn reply(result: &Value) -> String {
    format!(r#"{{"id":{{{{id}}}},"result":{result}}}"#)
}

fn error_reply(code: i64, message: &str) -> String {
    format!(r#"{{"id":{{{{id}}}},"error":{{"code":{code},"message":"{message}"}}}}"#)
}

/// What Codex answers `thread/name/set` with: `{}`, then `thread/name/updated`.
fn name_set() -> Vec<String> {
    fixture("name_set.jsonl")
        .lines()
        .map(str::to_string)
        .collect()
}

/// A temporary home folder (with a marker file in it) with a working folder, and an empty
/// `bin/` that is the whole PATH.
struct Fake {
    _dir: TempDir,
    home: PathBuf,
    bin: PathBuf,
}

impl Fake {
    fn new() -> Fake {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(home.join("work")).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(home.join("home-marker"), "").unwrap();
        Fake {
            _dir: dir,
            home,
            bin,
        }
    }

    fn env(&self) -> AgentEnv {
        AgentEnv {
            home: self.home.clone(),
            search_path: Some(self.bin.clone().into_os_string()),
        }
    }

    fn cwd(&self) -> PathBuf {
        self.home.join("work")
    }

    /// Puts a fake `codex` in `bin/` that answers `initialize` as Codex does and
    /// `thread/name/set` with `name_set`.
    fn codex(&self, name_set: Vec<String>) -> PathBuf {
        let init: Value = serde_json::from_str(&fixture("initialize.json")).unwrap();
        let script = CliScript {
            replies: vec![
                (r#""method":"initialize""#.to_string(), vec![reply(&init)]),
                ("\"thread/name/set\"".to_string(), name_set),
            ],
            ..CliScript::default()
        };
        write_recording_cli(&self.bin, Codex.executable(), &script).unwrap()
    }
}

fn ctx(env: &AgentEnv) -> AgentCtx<'_> {
    AgentCtx { env, dir: None }
}

/// Every line the fake read, as JSON.
fn sent(cli: &Path) -> Vec<Value> {
    read_recording(cli)
        .unwrap()
        .stdin
        .iter()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// Waits up to 5 seconds for `pid` to be gone.
fn wait_gone(pid: u32) {
    let platform = hub_platform::native();
    let deadline = Instant::now() + Duration::from_secs(5);
    while platform.is_alive(pid) {
        assert!(Instant::now() < deadline, "pid {pid} is still alive");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[tokio::test]
async fn rename_sets_the_name() {
    let fake = Fake::new();
    let cli = fake.codex(name_set());
    let env = fake.env();

    assert_eq!(
        CODEX_SESSIONS
            .rename(ctx(&env), ID, &fake.cwd(), "PRD-31 調查")
            .await,
        Ok(Renamed::Done)
    );
    let sent = sent(&cli);
    let requests: Vec<&Value> = sent
        .iter()
        .filter(|line| line.get("id").is_some())
        .collect();
    assert_eq!(
        requests
            .iter()
            .map(|line| line["method"].as_str().unwrap())
            .collect::<Vec<_>>(),
        vec!["initialize", "thread/name/set"]
    );
    assert_eq!(
        requests[1]["params"],
        json!({"threadId": ID, "name": "PRD-31 調查"})
    );
    let recording = read_recording(&cli).unwrap();
    assert!(recording.cwd.join("home-marker").is_file());
    wait_gone(recording.pid);
}

#[tokio::test]
async fn rename_needs_a_uuid() {
    let fake = Fake::new();
    let cli = fake.codex(name_set());
    let env = fake.env();

    for id in ["../x", "x"] {
        assert_eq!(
            CODEX_SESSIONS.rename(ctx(&env), id, &fake.cwd(), "n").await,
            Err(DriverError::HistoryMissing)
        );
    }
    assert!(read_recording(&cli).is_err(), "codex was started");
}

#[tokio::test]
async fn rename_errors() {
    let fake = Fake::new();
    fake.codex(vec![error_reply(-32600, "thread not found")]);
    let env = fake.env();
    assert_eq!(
        CODEX_SESSIONS.rename(ctx(&env), ID, &fake.cwd(), "n").await,
        Err(DriverError::Rejected("thread not found".to_string()))
    );

    let fake = Fake::new();
    let env = fake.env();
    assert_eq!(
        CODEX_SESSIONS.rename(ctx(&env), ID, &fake.cwd(), "n").await,
        Err(DriverError::CliNotFound)
    );
}

#[tokio::test]
async fn rename_in_another_account() {
    let fake = Fake::new();
    let account = fake.home.join(".codex-work");
    let cli = fake.codex(name_set());
    let env = fake.env();
    let ctx = AgentCtx {
        env: &env,
        dir: Some(&account),
    };

    assert_eq!(
        CODEX_SESSIONS.rename(ctx, ID, &fake.cwd(), "n").await,
        Ok(Renamed::Done)
    );
    assert_eq!(
        read_recording(&cli)
            .unwrap()
            .env
            .get("CODEX_HOME")
            .map(String::as_str),
        Some(account.to_string_lossy().as_ref())
    );
}
