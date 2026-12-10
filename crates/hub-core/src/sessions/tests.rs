use std::collections::BTreeSet;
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

pub(super) const START: i64 = 1_765_000_000;
pub(super) const S1: &str = "11111111-1111-1111-1111-111111111111";
pub(super) const S2: &str = "22222222-2222-2222-2222-222222222222";
pub(super) const S3: &str = "33333333-3333-3333-3333-333333333333";

/// A data folder with two agents of one kind: `ok` is available (CLI on the search path, folder
/// signed in), `off` is not signed in. Sessions are read through a script driver.
pub(super) struct Fixture {
    pub(super) _tmp: TempDir,
    pub(super) data: PathBuf,
    pub(super) home: PathBuf,
    pub(super) bin: PathBuf,
    /// A working folder that exists.
    pub(super) work: PathBuf,
    pub(super) script: PathBuf,
    pub(super) clock: Arc<ManualClock>,
    pub(super) driver: Arc<ScriptDriver>,
    pub(super) ok: Record,
    pub(super) off: Record,
}

impl Fixture {
    pub(super) fn new() -> Fixture {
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

    pub(super) fn env(&self) -> AgentEnv {
        AgentEnv {
            home: self.home.clone(),
            search_path: Some(self.bin.clone().into_os_string()),
        }
    }

    /// A new connection to the data folder's database.
    pub(super) fn conn(&self) -> Connection {
        store::open(&self.data).unwrap()
    }

    /// `Sessions` on a new connection, reading through the script driver.
    pub(super) fn open(&self) -> Sessions {
        self.open_with(Some(self.env()), self.driver.clone())
    }

    pub(super) fn open_with(
        &self,
        env: Option<AgentEnv>,
        driver: Arc<dyn SessionDriver>,
    ) -> Sessions {
        Sessions::new(
            Db::new(self.conn()),
            Log::new(&self.data),
            self.clock.clone(),
            env,
            Some(driver),
            None,
        )
    }

    /// `Sessions` with `git`, following the working folders every `poll` as the core does.
    pub(super) async fn open_with_git(&self, git: PathBuf, poll: std::time::Duration) -> Sessions {
        let sessions = Sessions::new(
            Db::new(self.conn()),
            Log::new(&self.data),
            self.clock.clone(),
            Some(self.env()),
            Some(self.driver.clone()),
            Some(git),
        );
        sessions.start_folders(poll).await.unwrap();
        sessions
    }

    /// The folder of a session in the work folder before git was asked: `Fixture` does not
    /// follow folders.
    pub(super) fn unknown_folder(&self) -> crate::folders::FolderView {
        crate::folders::FolderView {
            key: hub_platform::dir_key(&self.work),
            kind: crate::folders::FolderKind::Unknown,
            repo: None,
            subpath: None,
            branch: None,
            head: None,
            git_error: None,
            missing: false,
        }
    }

    pub(super) fn write_script(&self, script: Value) {
        std::fs::write(&self.script, script.to_string()).unwrap();
    }

    pub(super) fn work_str(&self) -> String {
        self.work.to_string_lossy().into_owned()
    }

    /// Puts a row in the list directly.
    pub(super) fn add_row(
        &self,
        id: &str,
        agent: &Record,
        agent_session_id: &str,
        title: &str,
        at: i64,
    ) {
        self.conn()
            .execute(
                "INSERT INTO sessions (id, agent_id, agent_session_id, cwd, title, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                rusqlite::params![id, agent.id, agent_session_id, self.work_str(), title, at],
            )
            .unwrap();
    }

    /// `(id, agent_id, agent_session_id, title, updated_at)` of every row, by id.
    pub(super) fn rows(&self) -> Vec<(String, String, String, String, i64)> {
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

    pub(super) fn log_text(&self) -> String {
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
    let list = fx.open().list().await.unwrap().0;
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
            state: SessionState::Ended,
            turn_running: false,
            exit_reason: None,
            resumable: Resumable {
                ok: true,
                reason: None
            },
            agent_status: Status::Ok,
            agent_hint: None,
            attention: None,
            pinned_at: None,
            last_sent_at: None,
            folder: fx.unknown_folder(),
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
    let list = fx.open().list().await.unwrap().0;
    assert_eq!(ids(&list), ["01C", "01B", "01A"]);
}

#[tokio::test]
async fn list_shows_the_agent_s_current_name() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "t", START);
    let sessions = fx.open();
    assert_eq!(sessions.list().await.unwrap().0[0].agent_name, "work");
    registry::rename(&mut fx.conn(), &fx.ok.id, "renamed").unwrap();
    assert_eq!(sessions.list().await.unwrap().0[0].agent_name, "renamed");
}

#[tokio::test]
async fn list_survives_reopening() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "one", START);
    fx.add_row("01B", &fx.off, S2, "two", START + 1);
    let sessions = fx.open();
    let before = sessions.list().await.unwrap().0;
    assert_eq!(before.len(), 2);
    drop(sessions);
    let after = fx.open().list().await.unwrap().0;
    assert_eq!(before, after);
}

#[tokio::test]
async fn delete_removes_only_the_row() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "one", START);
    fx.add_row("01B", &fx.ok, S2, "two", START + 1);
    let sessions = fx.open();
    sessions.delete("01A").await.unwrap();
    assert_eq!(ids(&sessions.list().await.unwrap().0), ["01B"]);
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

impl Fixture {
    /// Notes a resume of session `id` at `position` directly.
    pub(super) fn add_resume(&self, id: &str, position: usize) {
        db::add_resume(&self.conn(), id, position).unwrap();
    }

    /// `(session_id, position)` of every resume, in the order they were written.
    pub(super) fn resume_rows(&self) -> Vec<(String, i64)> {
        let conn = self.conn();
        let mut stmt = conn
            .prepare("SELECT session_id, position FROM session_resumes ORDER BY rowid")
            .unwrap();
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }
}

#[tokio::test]
async fn delete_removes_resume_rows() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "one", START);
    fx.add_row("01B", &fx.ok, S2, "two", START);
    fx.add_resume("01A", 2);
    fx.add_resume("01B", 1);
    fx.add_resume("01A", 5);
    assert_eq!(
        db::resumes(&fx.conn(), "01A").unwrap(),
        [2, 5],
        "read back, smallest first"
    );
    let sessions = fx.open();
    sessions.delete("01A").await.unwrap();
    assert_eq!(fx.resume_rows(), [("01B".to_string(), 1)]);
    assert!(db::resumes(&fx.conn(), "01A").unwrap().is_empty());

    // Not found: nothing is removed, the resumes of a missing row included.
    fx.add_resume("01Z", 3);
    assert_eq!(
        db::delete(&mut fx.conn(), "01Z"),
        Err(SessionError::SessionNotFound)
    );
    assert_eq!(
        fx.resume_rows(),
        [("01B".to_string(), 1), ("01Z".to_string(), 3)]
    );
    assert_eq!(
        sessions.delete("01Z").await,
        Err(SessionError::SessionNotFound)
    );
}

#[tokio::test]
async fn remove_agent_removes_resume_rows() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "one", START);
    fx.add_row("01B", &fx.ok, S2, "two", START);
    fx.add_row("01C", &fx.off, S1, "three", START);
    fx.add_resume("01A", 2);
    fx.add_resume("01B", 1);
    fx.add_resume("01C", 4);
    let sessions = fx.open();
    sessions.remove_agent(&fx.ok.id).await.unwrap();
    assert_eq!(fx.resume_rows(), [("01C".to_string(), 4)]);

    // The agent is missing: the transaction is rolled back, the resumes stay.
    fx.add_row("01D", &fx.off, S2, "four", START);
    fx.add_resume("01D", 1);
    fx.conn()
        .execute("UPDATE sessions SET agent_id = 'gone' WHERE id = '01D'", [])
        .unwrap();
    assert_eq!(
        sessions.remove_agent("gone").await,
        Err(SessionError::RemoveAgentNotFound)
    );
    assert_eq!(
        fx.resume_rows(),
        [("01C".to_string(), 4), ("01D".to_string(), 1)]
    );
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

impl Fixture {
    /// Registers another agent with its own folder under home, signed in or not.
    pub(super) fn add_agent(&self, folder: &str, name: &str, signed_in: bool) -> Record {
        let dir = self.home.join(folder);
        std::fs::create_dir_all(&dir).unwrap();
        if signed_in {
            std::fs::write(dir.join(".credentials.json"), "").unwrap();
        }
        let dir = dir.to_string_lossy().into_owned();
        let new = NewAgent {
            kind: "claude",
            dir: Some(&dir),
            name,
        };
        let prepared = registry::prepare(&self.env(), new).unwrap();
        registry::insert(&mut self.conn(), &prepared).unwrap()
    }

    /// The hint `registry::show` gives for an agent now.
    pub(super) fn hint(&self, agent: &Record) -> String {
        registry::show(vec![agent.clone()], &self.env())
            .remove(0)
            .hint
            .unwrap()
    }
}

#[tokio::test]
async fn existing_sorts_and_marks_added() {
    let fx = Fixture::new();
    let alt = fx.add_agent(".claude-alt", "alt", true);
    fx.write_script(json!({"existing": [
        {"agentSessionId": S1, "title": "hundred", "updatedAt": 100},
        {"agentSessionId": S2, "title": "unknown", "updatedAt": null},
        {"agentSessionId": S3, "title": "three hundred", "updatedAt": 300},
    ]}));
    let sessions = fx.open();
    // Asked with a trailing separator: normalized before use.
    let asked = format!("{}/", fx.work_str());
    sessions.import(&alt.id, S3, &asked).await.unwrap();
    let found = sessions.existing(&alt.id, &asked).await.unwrap();
    assert_eq!(
        found,
        vec![
            ExistingView {
                agent_session_id: S3.into(),
                title: "three hundred".into(),
                updated_at: Some(300),
                added: true,
            },
            ExistingView {
                agent_session_id: S1.into(),
                title: "hundred".into(),
                updated_at: Some(100),
                added: false,
            },
            ExistingView {
                agent_session_id: S2.into(),
                title: "unknown".into(),
                updated_at: None,
                added: false,
            },
        ]
    );
    let expected = ScriptCall::ListExisting {
        cwd: fx.work.clone(),
        dir: Some(fx.home.join(".claude-alt")),
    };
    assert_eq!(fx.driver.calls(), vec![expected.clone(), expected]);
    // The same session for another agent is not "added".
    let other = sessions.existing(&fx.ok.id, &asked).await.unwrap();
    assert!(other.iter().all(|s| !s.added));
    assert_eq!(
        fx.driver.calls().last(),
        Some(&ScriptCall::ListExisting {
            cwd: fx.work.clone(),
            dir: None,
        })
    );
}

#[tokio::test]
async fn existing_errors() {
    let fx = Fixture::new();
    fx.write_script(json!({"existing": [{"agentSessionId": S1, "title": "t", "updatedAt": 1}]}));
    let sessions = fx.open();
    let work = fx.work_str();
    assert_eq!(
        sessions.existing("nope", &work).await,
        Err(SessionError::AgentNotFound)
    );
    assert_eq!(
        sessions.existing(&fx.off.id, &work).await,
        Err(SessionError::AgentUnavailable(fx.hint(&fx.off)))
    );
    assert!(fx.driver.calls().is_empty());
    assert_eq!(
        sessions.existing(&fx.ok.id, "relative/x").await,
        Err(SessionError::CwdNotAbsolute("relative/x".into()))
    );
    let err = sessions.existing(&fx.ok.id, "").await.unwrap_err();
    assert_eq!(err, SessionError::CwdNotAbsolute(String::new()));
    assert_eq!(err.to_string(), "\"\" isn't an absolute path.");
    let missing = fx.work.join("missing").to_string_lossy().into_owned();
    assert_eq!(
        sessions.existing(&fx.ok.id, &missing).await,
        Err(SessionError::CwdNotFound(missing.clone()))
    );
    let file = fx.work.join("file.txt");
    std::fs::write(&file, "x").unwrap();
    let file = file.to_string_lossy().into_owned();
    assert_eq!(
        sessions.existing(&fx.ok.id, &file).await,
        Err(SessionError::CwdNotFound(file.clone()))
    );
    assert!(fx.driver.calls().is_empty());
}

#[tokio::test(start_paused = true)]
async fn existing_driver_failures() {
    let fx = Fixture::new();
    let sessions = fx.open();
    let work = fx.work_str();
    fx.write_script(json!({"listError": {"kind": "protocol", "message": "x"}}));
    assert_eq!(
        sessions.existing(&fx.ok.id, &work).await,
        Err(SessionError::ListFailed(
            "Unexpected reply from the CLI: x".into()
        ))
    );
    fx.write_script(json!({"listHang": true}));
    assert_eq!(
        sessions.existing(&fx.ok.id, &work).await,
        Err(SessionError::ListFailed(
            "No reply within 30 seconds.".into()
        ))
    );
}

#[tokio::test]
async fn import_adds_a_row() {
    let fx = Fixture::new();
    fx.write_script(json!({"existing": [
        {"agentSessionId": S1, "title": "T", "updatedAt": 123},
        {"agentSessionId": S2, "title": "other", "updatedAt": 5},
    ]}));
    let sessions = fx.open();
    let view = sessions
        .import(&fx.ok.id, S1, &format!("{}/", fx.work_str()))
        .await
        .unwrap();
    assert!(ulid::Ulid::from_string(&view.id).is_ok(), "{}", view.id);
    assert_eq!(
        view,
        SessionView {
            id: view.id.clone(),
            agent_id: fx.ok.id.clone(),
            agent_name: "work".into(),
            kind_name: "Claude Code".into(),
            agent_session_id: S1.into(),
            cwd: fx.work_str(),
            title: "T".into(),
            updated_at: 123,
            state: SessionState::Ended,
            turn_running: false,
            exit_reason: None,
            resumable: Resumable {
                ok: true,
                reason: None
            },
            agent_status: Status::Ok,
            agent_hint: None,
            attention: None,
            pinned_at: None,
            last_sent_at: None,
            folder: fx.unknown_folder(),
        }
    );
    assert_eq!(
        fx.rows(),
        vec![(
            view.id.clone(),
            fx.ok.id.clone(),
            S1.into(),
            "T".into(),
            123
        )]
    );
    assert_eq!(sessions.list().await.unwrap().0, vec![view]);
}

#[tokio::test]
async fn import_without_time_uses_now() {
    let fx = Fixture::new();
    fx.write_script(json!({"existing": [{"agentSessionId": S1, "title": "T", "updatedAt": null}]}));
    fx.clock.advance(42);
    let view = fx
        .open()
        .import(&fx.ok.id, S1, &fx.work_str())
        .await
        .unwrap();
    assert_eq!(view.updated_at, START + 42);
    assert_eq!(fx.rows()[0].4, START + 42);
}

#[tokio::test]
async fn import_errors() {
    let fx = Fixture::new();
    fx.write_script(json!({"existing": [{"agentSessionId": S1, "title": "T", "updatedAt": 1}]}));
    let sessions = fx.open();
    let work = fx.work_str();
    assert_eq!(
        sessions.import("nope", S1, &work).await,
        Err(SessionError::AgentNotFound)
    );
    assert_eq!(
        sessions.import(&fx.off.id, S1, &work).await,
        Err(SessionError::AgentUnavailable(fx.hint(&fx.off)))
    );
    assert_eq!(
        sessions.import(&fx.ok.id, S1, "relative/x").await,
        Err(SessionError::CwdNotAbsolute("relative/x".into()))
    );
    assert_eq!(
        sessions.import(&fx.ok.id, S1, "").await,
        Err(SessionError::CwdNotAbsolute(String::new()))
    );
    let missing = fx.work.join("missing").to_string_lossy().into_owned();
    assert_eq!(
        sessions.import(&fx.ok.id, S1, &missing).await,
        Err(SessionError::CwdNotFound(missing.clone()))
    );
    assert_eq!(
        sessions.import(&fx.ok.id, "../x", &work).await,
        Err(SessionError::BadSessionId)
    );
    assert!(fx.driver.calls().is_empty());
    assert_eq!(
        sessions.import(&fx.ok.id, S2, &work).await,
        Err(SessionError::SessionNotInFolder)
    );
    fx.write_script(json!({"listError": {"kind": "cli_not_found"}}));
    assert_eq!(
        sessions.import(&fx.ok.id, S1, &work).await,
        Err(SessionError::ListFailed(
            "The CLI wasn't found on PATH.".into()
        ))
    );
    fx.write_script(json!({"existing": [{"agentSessionId": S1, "title": "T", "updatedAt": 1}]}));
    sessions.import(&fx.ok.id, S1, &work).await.unwrap();
    assert_eq!(
        sessions.import(&fx.ok.id, S1, &work).await,
        Err(SessionError::AlreadyAdded)
    );
    assert_eq!(fx.rows().len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_imports_keep_one() {
    let fx = Fixture::new();
    fx.write_script(json!({"existing": [{"agentSessionId": S1, "title": "T", "updatedAt": 1}]}));
    let sessions = fx.open();
    let work = fx.work_str();
    let (a, b) = tokio::join!(
        sessions.import(&fx.ok.id, S1, &work),
        sessions.import(&fx.ok.id, S1, &work)
    );
    let results = [a, b];
    assert_eq!(
        results.iter().filter(|r| r.is_ok()).count(),
        1,
        "{results:?}"
    );
    assert_eq!(
        results
            .iter()
            .filter(|r| **r == Err(SessionError::AlreadyAdded))
            .count(),
        1,
        "{results:?}"
    );
    assert_eq!(fx.rows().len(), 1);
}

/// Lists one session, after removing the agent through another connection: the agent goes
/// away between the listing and the write.
struct RemovingDriver {
    data: PathBuf,
    agent_id: String,
}

#[async_trait::async_trait]
impl SessionDriver for RemovingDriver {
    async fn history(
        &self,
        _ctx: hub_agent::session::AgentCtx<'_>,
        _agent_session_id: &str,
        _cwd: &Path,
    ) -> Result<hub_agent::session::Transcript, DriverError> {
        Err(DriverError::HistoryMissing)
    }

    async fn list_existing(
        &self,
        _ctx: hub_agent::session::AgentCtx<'_>,
        _cwd: &Path,
    ) -> Result<Vec<hub_agent::session::ExistingSession>, DriverError> {
        let conn = store::open(&self.data).unwrap();
        registry::remove(&conn, &self.agent_id).unwrap();
        Ok(vec![hub_agent::session::ExistingSession {
            agent_session_id: S1.into(),
            title: "T".into(),
            updated_at: Some(1),
        }])
    }
}

#[tokio::test]
async fn import_after_agent_removed_leaves_no_orphan() {
    let fx = Fixture::new();
    let driver = Arc::new(RemovingDriver {
        data: fx.data.clone(),
        agent_id: fx.ok.id.clone(),
    });
    let sessions = fx.open_with(Some(fx.env()), driver);
    assert_eq!(
        sessions.import(&fx.ok.id, S1, &fx.work_str()).await,
        Err(SessionError::AgentNotFound)
    );
    assert!(fx.rows().is_empty());
}

fn history_items() -> Value {
    json!([
        {"type": "user", "text": "hi"},
        {"type": "assistant", "text": "hello", "messageId": "m1"},
        {"type": "tool", "title": "Read src/main.rs", "ok": null},
    ])
}

fn parsed_items() -> Vec<Item> {
    serde_json::from_value(history_items()).unwrap()
}

#[tokio::test]
async fn items_returns_the_history() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "T", START);
    fx.write_script(json!({"history": {
        S1: {"items": history_items(), "title": "T", "updatedAt": START},
    }}));
    let sessions = fx.open();
    let before = sessions.list().await.unwrap().0.remove(0);
    let view = sessions.items("01A").await.unwrap();
    assert_eq!(view, ended_items(parsed_items(), false, before));
    assert_eq!(fx.log_text(), "");
}

#[tokio::test]
async fn items_updates_title_and_time() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "Old", 100);
    fx.add_row("01B", &fx.ok, S2, "B", 200);
    fx.write_script(json!({"history": {
        S1: {"items": history_items(), "title": "New", "updatedAt": 999},
        S2: {"items": [], "title": null, "updatedAt": null},
    }}));
    let sessions = fx.open();
    assert_eq!(ids(&sessions.list().await.unwrap().0), ["01B", "01A"]);
    let view = sessions.items("01A").await.unwrap();
    assert!(!view.unavailable);
    assert_eq!(view.session.title, "New");
    assert_eq!(view.session.updated_at, 999);
    let list = sessions.list().await.unwrap().0;
    assert_eq!(ids(&list), ["01A", "01B"]);
    assert_eq!(list[0], view.session);

    // No title or time in the record: the stored ones stay.
    let view = sessions.items("01B").await.unwrap();
    assert_eq!(
        (view.session.title.as_str(), view.session.updated_at),
        ("B", 200)
    );

    // The same values as stored: nothing changes, no error.
    let view = sessions.items("01A").await.unwrap();
    assert_eq!(
        (view.session.title.as_str(), view.session.updated_at),
        ("New", 999)
    );

    // Only a time: the title stays.
    fx.write_script(json!({"history": {
        S2: {"items": [], "title": null, "updatedAt": 300},
    }}));
    let view = sessions.items("01B").await.unwrap();
    assert_eq!(
        (view.session.title.as_str(), view.session.updated_at),
        ("B", 300)
    );
    let rows = fx.rows();
    assert_eq!((rows[0].3.as_str(), rows[0].4), ("New", 999));
    assert_eq!((rows[1].3.as_str(), rows[1].4), ("B", 300));
}

#[tokio::test]
async fn items_unavailable_when_history_is_missing() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "T", START);
    fx.add_row("01B", &fx.ok, S2, "T2", START);
    fx.write_script(json!({"history": {
        S2: {"error": {"kind": "history_missing"}},
    }}));
    let sessions = fx.open();
    for id in ["01A", "01B"] {
        let before = sessions
            .list()
            .await
            .unwrap()
            .0
            .into_iter()
            .find(|s| s.id == id)
            .unwrap();
        let view = sessions.items(id).await.unwrap();
        assert_eq!(view, ended_items(Vec::new(), true, before));
    }
    assert_eq!(fx.log_text(), "");
}

#[tokio::test(start_paused = true)]
async fn items_unavailable_on_other_errors_and_logs_why() {
    let fx = Fixture::new();
    let s4 = "44444444-4444-4444-4444-444444444444";
    fx.add_row("01A", &fx.ok, S1, "T", START);
    fx.add_row("01B", &fx.ok, S2, "T", START);
    fx.add_row("01C", &fx.ok, S3, "T", START);
    fx.add_row("01D", &fx.ok, s4, "T", START);
    fx.write_script(json!({"history": {
        S1: {"error": {"kind": "cli_not_found"}},
        S2: {"error": {"kind": "spawn", "message": "access denied"}},
        S3: {"error": {"kind": "protocol", "message": "x"}},
        s4: {"hang": true},
    }}));
    let sessions = fx.open();
    let cases = [
        ("01A", "The CLI wasn't found on PATH."),
        ("01B", "Couldn't start the CLI: access denied"),
        ("01C", "Unexpected reply from the CLI: x"),
        ("01D", "No reply within 30 seconds."),
    ];
    for (n, (id, reason)) in cases.into_iter().enumerate() {
        let view = sessions.items(id).await.unwrap();
        assert!(view.unavailable, "{id}");
        assert!(view.items.is_empty(), "{id}");
        assert_eq!(view.session.title, "T");
        let log = fx.log_text();
        let lines: Vec<&str> = log.lines().collect();
        assert_eq!(lines.len(), n + 1, "{log}");
        assert!(
            lines[n].ends_with(&format!("ERROR Couldn't read session {id}: {reason}")),
            "{log}"
        );
    }
}

#[tokio::test]
async fn items_ignores_agent_status() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.off, S1, "T", START);
    fx.write_script(json!({"history": {
        S1: {"items": history_items(), "title": "T", "updatedAt": START},
    }}));
    let empty = fx.work.join("no-cli");
    std::fs::create_dir_all(&empty).unwrap();
    let env = AgentEnv {
        home: fx.home.clone(),
        search_path: Some(empty.into_os_string()),
    };
    let sessions = fx.open_with(Some(env), fx.driver.clone());
    let view = sessions.items("01A").await.unwrap();
    assert!(!view.unavailable);
    assert_eq!(view.items, parsed_items());
    assert_eq!(
        fx.driver.calls(),
        vec![ScriptCall::History {
            agent_session_id: S1.into(),
            cwd: fx.work.clone(),
            dir: Some(fx.home.join(".claude-off")),
        }]
    );
}

#[tokio::test]
async fn items_of_missing_session_is_not_found() {
    let fx = Fixture::new();
    assert_eq!(
        fx.open().items("nope").await,
        Err(SessionError::SessionNotFound)
    );
    assert!(fx.driver.calls().is_empty());
}

#[tokio::test]
async fn without_home_only_driver_calls_fail() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "T", START);
    fx.add_row("01B", &fx.off, S2, "T", START);
    fx.write_script(json!({
        "existing": [{"agentSessionId": S3, "title": "T", "updatedAt": 1}],
        "history": {S1: {"items": [], "title": "T", "updatedAt": START}},
    }));
    let sessions = fx.open_with(None, fx.driver.clone());
    let no_home = SessionError::Internal(hub_platform::NO_HOME_MESSAGE.to_string());
    let work = fx.work_str();
    assert_eq!(
        sessions.existing(&fx.ok.id, &work).await.unwrap_err(),
        no_home
    );
    assert_eq!(
        sessions.import(&fx.ok.id, S3, &work).await.unwrap_err(),
        no_home
    );
    assert_eq!(sessions.items("01A").await.unwrap_err(), no_home);
    assert!(fx.driver.calls().is_empty());
    assert_eq!(sessions.list().await.unwrap().0.len(), 2);
    sessions.delete("01A").await.unwrap();
    sessions.remove_agent(&fx.off.id).await.unwrap();
    assert!(sessions.list().await.unwrap().0.is_empty());
}

/// The items view of an ended session.
pub(super) fn ended_items(items: Vec<Item>, unavailable: bool, session: SessionView) -> ItemsView {
    ItemsView {
        items,
        unavailable,
        session,
        pending: Vec::new(),
        queued: Vec::new(),
        turn_running: false,
        seq: 0,
        model: None,
        mode: None,
        models: None,
        modes: None,
        usage: None,
    }
}

/// A folder that changes goes out as a `session.patch` holding only `folder`, to each session
/// in it.
#[tokio::test(flavor = "multi_thread")]
async fn folder_goes_out_as_session_patch() {
    use crate::folders::probe::tests::{git, repo};
    use crate::sessions::live::tests::{live, subscribe};

    let fx = Fixture::new();
    let r = fx._tmp.path().join("r");
    repo(&r);
    // Each session gets an agent session id of its own.
    fx.write_script(live(json!({"agentSessionId": null}), json!({})));
    let sessions = fx
        .open_with_git(git(), std::time::Duration::from_millis(50))
        .await;
    let mut sub = subscribe(&sessions).await;
    let cwd = r.to_string_lossy().into_owned();
    let mut ids = BTreeSet::new();
    for _ in 0..2 {
        ids.insert(sessions.create(&fx.ok.id, &cwd, "hi").await.unwrap().id);
    }

    let mut patched = BTreeSet::new();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    while patched != ids {
        let event = tokio::time::timeout_at(deadline, sub.next())
            .await
            .unwrap_or_else(|_| panic!("only {patched:?} of {ids:?} got their folder"))
            .unwrap();
        let data = &event.data;
        if event.kind != "session.patch" || data.get("folder").is_none() {
            continue;
        }
        let keys: Vec<&String> = data.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["folder"], "{data}");
        assert_eq!(data["folder"]["kind"], "main", "{data}");
        let id = event.session.clone().unwrap();
        assert!(patched.insert(id.clone()), "{id} told twice: {data}");
    }
    sessions.shutdown().await;
}
