use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::http::StatusCode;
use hub_agent::AgentEnv;
use hub_agent::registry::{self, NewAgent, Record};
use hub_agent::session::DriverError;
use hub_agent::session::script::{ScriptCall, ScriptDriver};
use hub_platform::testing::write_fake_cli;
use rusqlite::Connection;
use serde_json::{Value, json};
use tempfile::TempDir;

use super::*;
use crate::clock::ManualClock;
use crate::store;

const START: i64 = 1_765_000_000;
const S1: &str = "11111111-1111-1111-1111-111111111111";
const S2: &str = "22222222-2222-2222-2222-222222222222";
const S3: &str = "33333333-3333-3333-3333-333333333333";

/// A data folder with two agents of one kind: `ok` is available (CLI on the search path, folder
/// signed in), `off` is not signed in. Sessions are read through a script driver.
struct Fixture {
    _tmp: TempDir,
    data: PathBuf,
    home: PathBuf,
    bin: PathBuf,
    /// A working folder that exists.
    work: PathBuf,
    script: PathBuf,
    clock: Arc<ManualClock>,
    driver: Arc<ScriptDriver>,
    ok: Record,
    off: Record,
}

impl Fixture {
    fn new() -> Fixture {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_path_buf();
        let (data, home, bin, work) = (
            root.join("data"),
            root.join("home"),
            root.join("bin"),
            root.join("work"),
        );
        for d in [&data, &home, &bin, &work] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        std::fs::write(home.join(".claude").join(".credentials.json"), "").unwrap();
        std::fs::create_dir_all(home.join(".claude-off")).unwrap();
        write_fake_cli(&bin, "claude", "1.0 (Claude Code)").unwrap();
        let script = root.join("script.json");
        std::fs::write(&script, "{}").unwrap();

        let env = AgentEnv {
            home: home.clone(),
            search_path: Some(bin.clone().into_os_string()),
        };
        let mut conn = store::open(&data).unwrap();
        let mut add = |dir: Option<&str>, name: &str| {
            let new = NewAgent {
                kind: "claude",
                dir,
                name,
            };
            let prepared = registry::prepare(&env, new).unwrap();
            registry::insert(&mut conn, &prepared).unwrap()
        };
        let ok = add(None, "work");
        let off_dir = home.join(".claude-off").to_string_lossy().into_owned();
        let off = add(Some(&off_dir), "off");
        Fixture {
            _tmp: tmp,
            data,
            home,
            bin,
            work,
            driver: Arc::new(ScriptDriver::new(script.clone())),
            script,
            clock: Arc::new(ManualClock::new(START)),
            ok,
            off,
        }
    }

    fn env(&self) -> AgentEnv {
        AgentEnv {
            home: self.home.clone(),
            search_path: Some(self.bin.clone().into_os_string()),
        }
    }

    /// A new connection to the data folder's database.
    fn conn(&self) -> Connection {
        store::open(&self.data).unwrap()
    }

    /// `Sessions` on a new connection, reading through the script driver.
    fn open(&self) -> Sessions {
        self.open_with(Some(self.env()), self.driver.clone())
    }

    fn open_with(&self, env: Option<AgentEnv>, driver: Arc<dyn SessionDriver>) -> Sessions {
        Sessions::new(
            Db::new(self.conn()),
            Log::new(&self.data),
            self.clock.clone(),
            env,
            Some(driver),
        )
    }

    fn write_script(&self, script: Value) {
        std::fs::write(&self.script, script.to_string()).unwrap();
    }

    fn work_str(&self) -> String {
        self.work.to_string_lossy().into_owned()
    }

    /// Puts a row in the list directly.
    fn add_row(&self, id: &str, agent: &Record, agent_session_id: &str, title: &str, at: i64) {
        self.conn()
            .execute(
                "INSERT INTO sessions (id, agent_id, agent_session_id, cwd, title, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                rusqlite::params![id, agent.id, agent_session_id, self.work_str(), title, at],
            )
            .unwrap();
    }

    /// `(id, agent_id, agent_session_id, title, updated_at)` of every row, by id.
    fn rows(&self) -> Vec<(String, String, String, String, i64)> {
        let conn = self.conn();
        let mut stmt = conn
            .prepare(
                "SELECT id, agent_id, agent_session_id, title, updated_at FROM sessions ORDER BY id",
            )
            .unwrap();
        stmt.query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
    }

    fn log_text(&self) -> String {
        std::fs::read_to_string(Log::new(&self.data).path()).unwrap_or_default()
    }
}

fn ids(views: &[SessionView]) -> Vec<&str> {
    views.iter().map(|v| v.id.as_str()).collect()
}

#[test]
fn errors_have_their_codes_and_messages() {
    let cases = [
        (
            SessionError::SessionNotFound,
            404,
            "SESSION_NOT_FOUND",
            "Session not found.",
        ),
        (
            SessionError::AgentNotFound,
            404,
            "AGENT_NOT_FOUND",
            "Agent not found.",
        ),
        (
            SessionError::RemoveAgentNotFound,
            404,
            "NOT_FOUND",
            "Agent not found.",
        ),
        (
            SessionError::AgentUnavailable("Run claude in a terminal to sign in".into()),
            409,
            "AGENT_UNAVAILABLE",
            "Run claude in a terminal to sign in",
        ),
        (
            SessionError::AlreadyAdded,
            409,
            "ALREADY_ADDED",
            "This session is already in the list.",
        ),
        (
            SessionError::CwdNotAbsolute("relative/x".into()),
            400,
            "CWD_NOT_ABSOLUTE",
            "relative/x isn't an absolute path.",
        ),
        (
            SessionError::CwdNotAbsolute(String::new()),
            400,
            "CWD_NOT_ABSOLUTE",
            "\"\" isn't an absolute path.",
        ),
        (
            SessionError::CwdNotFound("D:\\nowhere".into()),
            400,
            "CWD_NOT_FOUND",
            "D:\\nowhere doesn't exist or isn't a folder.",
        ),
        (
            SessionError::BadSessionId,
            400,
            "BAD_SESSION_ID",
            "Not a valid session id.",
        ),
        (
            SessionError::SessionNotInFolder,
            404,
            "SESSION_NOT_IN_FOLDER",
            "This session isn't in that folder.",
        ),
        (
            SessionError::ListFailed("The CLI wasn't found on PATH.".into()),
            502,
            "LIST_FAILED",
            "The CLI wasn't found on PATH.",
        ),
        (
            SessionError::Internal("disk I/O error".into()),
            500,
            "INTERNAL",
            "disk I/O error",
        ),
    ];
    for (err, status, code, message) in cases {
        assert_eq!(
            err.status(),
            StatusCode::from_u16(status).unwrap(),
            "{err:?}"
        );
        assert_eq!(err.code(), code, "{err:?}");
        assert_eq!(err.to_string(), message, "{err:?}");
    }
}

#[test]
fn driver_reasons() {
    let cases = [
        (
            DriverError::CliNotFound,
            "The CLI wasn't found on PATH.".to_string(),
        ),
        (
            DriverError::Spawn("access denied".into()),
            "Couldn't start the CLI: access denied".to_string(),
        ),
        (
            DriverError::Protocol("x".into()),
            "Unexpected reply from the CLI: x".to_string(),
        ),
        (
            DriverError::HistoryMissing,
            "This session's history is no longer available.".to_string(),
        ),
        (
            DriverError::Rejected("no".into()),
            DriverError::Rejected("no".into()).to_string(),
        ),
        (DriverError::Exited, DriverError::Exited.to_string()),
    ];
    for (err, reason) in cases {
        assert_eq!(driver_reason(&err), reason, "{err:?}");
    }
    assert_eq!(TIMEOUT_REASON, "No reply within 30 seconds.");
    assert_eq!(DRIVER_TIMEOUT, std::time::Duration::from_secs(30));
}

#[tokio::test]
async fn list_is_newest_first() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "old", START - 100);
    fx.add_row("01B", &fx.ok, S2, "new", START + 100);
    fx.add_row("01C", &fx.off, S3, "mid", START);
    let list = fx.open().list().await.unwrap();
    assert_eq!(ids(&list), ["01B", "01C", "01A"]);
    assert_eq!(
        list[0],
        SessionView {
            id: "01B".into(),
            agent_id: fx.ok.id.clone(),
            agent_name: "work".into(),
            kind_name: "Claude Code".into(),
            agent_session_id: S2.into(),
            cwd: fx.work_str(),
            title: "new".into(),
            updated_at: START + 100,
        }
    );
    assert_eq!(list[1].agent_name, "off");
    assert_eq!(list[1].title, "mid");
    assert_eq!(list[2].updated_at, START - 100);

    // The same time: the newer id first.
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "a", START);
    fx.add_row("01C", &fx.ok, S3, "c", START);
    fx.add_row("01B", &fx.ok, S2, "b", START);
    let list = fx.open().list().await.unwrap();
    assert_eq!(ids(&list), ["01C", "01B", "01A"]);
}

#[tokio::test]
async fn list_shows_the_agent_s_current_name() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "t", START);
    let sessions = fx.open();
    assert_eq!(sessions.list().await.unwrap()[0].agent_name, "work");
    registry::rename(&mut fx.conn(), &fx.ok.id, "renamed").unwrap();
    assert_eq!(sessions.list().await.unwrap()[0].agent_name, "renamed");
}

#[tokio::test]
async fn list_survives_reopening() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "one", START);
    fx.add_row("01B", &fx.off, S2, "two", START + 1);
    let sessions = fx.open();
    let before = sessions.list().await.unwrap();
    assert_eq!(before.len(), 2);
    drop(sessions);
    let after = fx.open().list().await.unwrap();
    assert_eq!(before, after);
}

#[tokio::test]
async fn delete_removes_only_the_row() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "one", START);
    fx.add_row("01B", &fx.ok, S2, "two", START + 1);
    let sessions = fx.open();
    sessions.delete("01A").await.unwrap();
    assert_eq!(ids(&sessions.list().await.unwrap()), ["01B"]);
    assert!(fx.rows().iter().all(|r| r.0 != "01A"));
    assert_eq!(fx.rows().len(), 1);
    // The agent is untouched.
    assert!(registry::record(&fx.conn(), &fx.ok.id).is_ok());
    assert!(fx.driver.calls().is_empty());
    assert_eq!(
        sessions.delete("01A").await,
        Err(SessionError::SessionNotFound)
    );
}

#[tokio::test]
async fn remove_agent_takes_its_sessions() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "one", START);
    fx.add_row("01B", &fx.ok, S2, "two", START);
    fx.add_row("01C", &fx.off, S1, "three", START);
    let sessions = fx.open();
    sessions.remove_agent(&fx.ok.id).await.unwrap();
    assert!(matches!(
        registry::record(&fx.conn(), &fx.ok.id),
        Err(hub_agent::AgentError::NotFound)
    ));
    let rows = fx.rows();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, "01C");
    assert_eq!(rows[0].1, fx.off.id);
    assert!(fx.driver.calls().is_empty());
}

#[tokio::test]
async fn remove_missing_agent_is_not_found() {
    let fx = Fixture::new();
    let err = fx.open().remove_agent("nope").await.unwrap_err();
    assert_eq!(err, SessionError::RemoveAgentNotFound);
    assert_eq!(err.status(), StatusCode::NOT_FOUND);
    assert_eq!(err.code(), "NOT_FOUND");
    assert_eq!(err.to_string(), "Agent not found.");
}
