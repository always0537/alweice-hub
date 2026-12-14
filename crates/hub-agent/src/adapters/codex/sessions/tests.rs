//! Listing and reading Codex's conversations, against fake `codex` CLIs and records Codex
//! 0.149.1 wrote.

use std::path::{MAIN_SEPARATOR, Path, PathBuf};

use hub_platform::testing::{CliScript, read_recording, write_recording_cli};
use serde_json::{Value, json};
use tempfile::TempDir;

use super::CODEX_SESSIONS;
use crate::adapters::codex::{Codex, rollout};
use crate::session::{
    AgentCtx, DriverError, ExistingSession, SessionDriver, StartSpec, Transcript,
};
use crate::{AgentEnv, AgentKind};

const ID: &str = "01a27250-adad-7470-b315-78e2f547426a";

fn fixture_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/codex")
        .join(name)
}

/// A response line to the request read, without `jsonrpc` as Codex writes it.
fn reply(result: &Value) -> String {
    format!(r#"{{"id":{{{{id}}}},"result":{result}}}"#)
}

/// An error response line to the request read.
fn error_reply(code: i64, message: &str) -> String {
    format!(r#"{{"id":{{{{id}}}},"error":{{"code":{code},"message":"{message}"}}}}"#)
}

/// A temporary home folder with a working folder in it, and an empty `bin/` that is the whole
/// PATH.
struct Fake {
    dir: TempDir,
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
        Fake { dir, home, bin }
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

    /// The default account's folder.
    fn account(&self) -> PathBuf {
        self.home.join(".codex")
    }

    /// Puts a fake `codex` in `bin/` that answers `initialize` as Codex does, then by
    /// `replies` (the first rule whose text is in the line read wins).
    fn codex(&self, replies: Vec<(&str, String)>) -> PathBuf {
        let init = std::fs::read_to_string(fixture_path("initialize.json")).unwrap();
        let init: Value = serde_json::from_str(&init).unwrap();
        let mut rules = vec![("\"initialize\"".to_string(), vec![reply(&init)])];
        rules.extend(
            replies
                .into_iter()
                .map(|(on, out)| (on.to_string(), vec![out])),
        );
        let script = CliScript {
            replies: rules,
            ..CliScript::default()
        };
        write_recording_cli(&self.bin, Codex.executable(), &script).unwrap()
    }

    /// `thread_list.json` with `__CWD__` made the working folder.
    fn thread_list(&self) -> Value {
        let text = std::fs::read_to_string(fixture_path("thread_list.json")).unwrap();
        let cwd = serde_json::to_string(&self.cwd()).unwrap();
        serde_json::from_str(&text.replace("__CWD__", &cwd[1..cwd.len() - 1])).unwrap()
    }

    /// Puts the record `rollouts/<name>` at `path`.
    fn record(&self, path: &Path, name: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::copy(fixture_path("rollouts").join(name), path).unwrap();
    }
}

fn ctx(env: &AgentEnv) -> AgentCtx<'_> {
    AgentCtx { env, dir: None }
}

/// The params of each request named `method` the fake CLI at `cli` read.
fn sent(cli: &Path, method: &str) -> Vec<Value> {
    read_recording(cli)
        .unwrap()
        .stdin
        .iter()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|message| message["method"] == method)
        .map(|message| message["params"].clone())
        .collect()
}

fn thread(id: &str, cwd: &Path, name: Value, preview: Value, updated_at: i64) -> Value {
    json!({
        "id": id,
        "preview": preview,
        "updatedAt": updated_at,
        "path": "C:\\Users\\someone\\.codex\\sessions\\2026\\12\\14\\rollout-x.jsonl",
        "cwd": cwd,
        "source": "cli",
        "name": name,
        "turns": [],
    })
}

fn page(threads: Vec<Value>, next: Value) -> Value {
    json!({"data": threads, "nextCursor": next, "backwardsCursor": null})
}

fn existing(id: &str, title: &str, updated_at: i64) -> ExistingSession {
    ExistingSession {
        agent_session_id: id.to_string(),
        title: title.to_string(),
        updated_at: Some(updated_at),
    }
}

#[tokio::test]
async fn list_keeps_this_folder() {
    let fake = Fake::new();
    let cli = fake.codex(vec![("\"thread/list\"", reply(&fake.thread_list()))]);
    let env = fake.env();

    assert_eq!(
        CODEX_SESSIONS.list_existing(ctx(&env), &fake.cwd()).await,
        Ok(vec![existing(
            "01a27257-c529-72f0-b78b-48067363eaf3",
            "probe name loaded",
            1797214684
        )])
    );
    let params = sent(&cli, "thread/list");
    assert_eq!(
        params,
        vec![json!({
            "cwd": fake.cwd().to_string_lossy(),
            "sourceKinds": ["cli", "vscode", "exec", "appServer", "unknown"],
            "archived": false,
            "limit": 100,
        })]
    );
    // Codex leaves subagents' conversations out when no `subAgent…` source is asked for.
    assert!(
        params[0]["sourceKinds"]
            .as_array()
            .unwrap()
            .iter()
            .all(|kind| !kind.as_str().unwrap().starts_with("subAgent"))
    );
}

#[tokio::test]
async fn list_reads_every_page() {
    let fake = Fake::new();
    let cwd = fake.cwd();
    let first = "01a27250-0000-7000-8000-000000000001";
    let second = "01a27250-0000-7000-8000-000000000002";
    let cli = fake.codex(vec![
        (
            "\"cursor\":\"c2\"",
            reply(&page(
                vec![thread(second, &cwd, json!("two"), json!(null), 2)],
                json!(null),
            )),
        ),
        (
            "\"thread/list\"",
            reply(&page(
                vec![thread(first, &cwd, json!("one"), json!(null), 1)],
                json!("c2"),
            )),
        ),
    ]);
    let env = fake.env();

    assert_eq!(
        CODEX_SESSIONS.list_existing(ctx(&env), &cwd).await,
        Ok(vec![existing(first, "one", 1), existing(second, "two", 2)])
    );
    let params = sent(&cli, "thread/list");
    assert_eq!(params.len(), 2);
    assert!(params[0].get("cursor").is_none());
    assert_eq!(params[1]["cursor"], "c2");
}

#[tokio::test]
async fn list_titles_and_ids() {
    let fake = Fake::new();
    let cwd = fake.cwd();
    let preview = "Run the shell command `echo hi`. Then reply with just: done";
    fake.codex(vec![(
        "\"thread/list\"",
        reply(&page(
            vec![
                thread(ID, &cwd, json!(null), json!(preview), 5),
                thread(
                    "01a27250-0000-7000-8000-000000000009",
                    &cwd,
                    json!(null),
                    json!(null),
                    6,
                ),
                thread("not-a-uuid", &cwd, json!("bad"), json!(null), 7),
            ],
            json!(null),
        )),
    )]);
    let env = fake.env();

    assert_eq!(
        CODEX_SESSIONS.list_existing(ctx(&env), &cwd).await,
        Ok(vec![
            existing(ID, preview, 5),
            existing("01a27250-0000-7000-8000-000000000009", "", 6),
        ])
    );
}

#[tokio::test]
async fn list_compares_folders_by_key() {
    let fake = Fake::new();
    let cwd = fake.cwd();
    let trailing = PathBuf::from(format!("{}{MAIN_SEPARATOR}", cwd.to_string_lossy()));
    let upper = PathBuf::from(cwd.to_string_lossy().to_uppercase());
    let case_id = "01a27250-0000-7000-8000-000000000003";
    let threads = vec![
        thread(ID, &trailing, json!("slash"), json!(null), 1),
        thread(case_id, &upper, json!("case"), json!(null), 2),
    ];
    // Folders differ only in case on Windows; on Linux another case is another folder.
    let expected = if cfg!(windows) {
        vec![existing(ID, "slash", 1), existing(case_id, "case", 2)]
    } else {
        vec![existing(ID, "slash", 1)]
    };
    fake.codex(vec![(
        "\"thread/list\"",
        reply(&page(threads, json!(null))),
    )]);
    let env = fake.env();

    assert_eq!(
        CODEX_SESSIONS.list_existing(ctx(&env), &cwd).await,
        Ok(expected)
    );
}

#[tokio::test]
async fn list_errors() {
    let fake = Fake::new();
    fake.codex(vec![("\"thread/list\"", error_reply(-32600, "nope"))]);
    let env = fake.env();
    assert_eq!(
        CODEX_SESSIONS.list_existing(ctx(&env), &fake.cwd()).await,
        Err(DriverError::Rejected("nope".to_string()))
    );

    let fake = Fake::new();
    let env = fake.env();
    assert_eq!(
        CODEX_SESSIONS.list_existing(ctx(&env), &fake.cwd()).await,
        Err(DriverError::CliNotFound)
    );
}

/// The `thread/read` result of a conversation whose record is at `path`.
fn read_result(path: &str, name: Value, preview: Value) -> Value {
    json!({"thread": {
        "id": ID,
        "path": path,
        "name": name,
        "preview": preview,
        "updatedAt": 1797214219,
        "turns": [],
    }})
}

/// `path` as Codex gives it for a conversation it has not loaded: with `\\?\` on Windows.
fn codex_spelling(path: &Path) -> String {
    let path = path.to_string_lossy().into_owned();
    #[cfg(windows)]
    let path = format!(r"\\?\{path}");
    path
}

/// The record's path in the account folder `account`.
fn record_in(account: &Path) -> PathBuf {
    account
        .join("sessions")
        .join("2026")
        .join("12")
        .join("14")
        .join("rollout-x.jsonl")
}

fn proj() -> &'static Path {
    Path::new("C:\\work\\proj")
}

/// The items of `rollouts/turn_command.jsonl`.
fn turn_command_items() -> Vec<crate::session::Item> {
    rollout::read(&fixture_path("rollouts").join("turn_command.jsonl"), proj()).unwrap()
}

#[tokio::test]
async fn history_reads_the_rollout() {
    let fake = Fake::new();
    let record = record_in(&fake.account());
    fake.record(&record, "turn_command.jsonl");
    let cli = fake.codex(vec![(
        "\"thread/read\"",
        reply(&read_result(
            &codex_spelling(&record),
            json!(null),
            json!("p"),
        )),
    )]);
    let env = fake.env();

    assert_eq!(
        CODEX_SESSIONS.history(ctx(&env), ID, proj()).await,
        Ok(Transcript {
            items: turn_command_items(),
            title: Some("p".to_string()),
            title_by_user: false,
            updated_at: Some(1797214219),
        })
    );
    assert_eq!(
        sent(&cli, "thread/read"),
        vec![json!({"threadId": ID, "includeTurns": false})]
    );
}

#[tokio::test]
async fn history_prefers_the_name() {
    for (name, preview, title, by_user) in [
        (
            json!("probe name not loaded"),
            json!("p"),
            Some("probe name not loaded"),
            true,
        ),
        (json!(null), json!(null), None, false),
    ] {
        let fake = Fake::new();
        let record = record_in(&fake.account());
        fake.record(&record, "turn_command.jsonl");
        fake.codex(vec![(
            "\"thread/read\"",
            reply(&read_result(&codex_spelling(&record), name, preview)),
        )]);
        let env = fake.env();

        let transcript = CODEX_SESSIONS.history(ctx(&env), ID, proj()).await.unwrap();
        assert_eq!(transcript.title.as_deref(), title);
        assert_eq!(transcript.title_by_user, by_user);
    }
}

#[tokio::test]
async fn history_reads_only_under_sessions() {
    let fake = Fake::new();
    let elsewhere = fake.dir.path().join("elsewhere").join("rollout.jsonl");
    fake.record(&elsewhere, "turn_command.jsonl");
    let sessions = fake.account().join("sessions");
    std::fs::create_dir_all(&sessions).unwrap();
    let secret = fake.account().join("secret.jsonl");
    fake.record(&secret, "turn_command.jsonl");
    let climbing = sessions.join("..").join("secret.jsonl");

    for path in [elsewhere, climbing] {
        fake.codex(vec![(
            "\"thread/read\"",
            reply(&read_result(
                &codex_spelling(&path),
                json!(null),
                json!("p"),
            )),
        )]);
        let env = fake.env();
        assert_eq!(
            CODEX_SESSIONS.history(ctx(&env), ID, proj()).await,
            Err(DriverError::HistoryMissing),
            "{}",
            path.display()
        );
    }
}

#[tokio::test]
async fn history_errors() {
    let fake = Fake::new();
    let cli = fake.codex(vec![]);
    let env = fake.env();
    assert_eq!(
        CODEX_SESSIONS.history(ctx(&env), "../x", proj()).await,
        Err(DriverError::HistoryMissing)
    );
    assert_eq!(
        read_recording(&cli).err().map(|e| e.kind()),
        Some(std::io::ErrorKind::NotFound)
    );

    let fake = Fake::new();
    fake.codex(vec![(
        "\"thread/read\"",
        error_reply(-32600, "thread not found"),
    )]);
    let env = fake.env();
    assert_eq!(
        CODEX_SESSIONS.history(ctx(&env), ID, proj()).await,
        Err(DriverError::HistoryMissing)
    );
}

#[tokio::test]
async fn history_in_another_account() {
    let fake = Fake::new();
    let account = fake.home.join(".codex-work");
    let record = record_in(&account);
    fake.record(&record, "turn_command.jsonl");
    let cli = fake.codex(vec![(
        "\"thread/read\"",
        reply(&read_result(
            &codex_spelling(&record),
            json!(null),
            json!("p"),
        )),
    )]);
    let env = fake.env();
    let ctx = AgentCtx {
        env: &env,
        dir: Some(&account),
    };

    let transcript = CODEX_SESSIONS.history(ctx, ID, proj()).await.unwrap();
    assert_eq!(transcript.items, turn_command_items());
    assert_eq!(
        read_recording(&cli)
            .unwrap()
            .env
            .get("CODEX_HOME")
            .map(String::as_str),
        Some(account.to_string_lossy().as_ref())
    );

    // The default account's sessions are another account's here.
    let default_record = record_in(&fake.account());
    fake.record(&default_record, "turn_command.jsonl");
    fake.codex(vec![(
        "\"thread/read\"",
        reply(&read_result(
            &codex_spelling(&default_record),
            json!(null),
            json!("p"),
        )),
    )]);
    assert_eq!(
        CODEX_SESSIONS.history(ctx, ID, proj()).await,
        Err(DriverError::HistoryMissing)
    );
}

#[tokio::test]
async fn sessions_driver_is_codex_sessions() {
    let fake = Fake::new();
    let env = fake.env();
    let driver = Codex.sessions();
    assert_eq!(
        driver.list_existing(ctx(&env), &fake.cwd()).await,
        Err(DriverError::CliNotFound)
    );
    let spec = StartSpec {
        cwd: fake.cwd(),
        resume: None,
        agent_mcp: None,
    };
    // Starting is supported now: without codex on PATH it fails as any start would.
    assert_eq!(
        driver.start(ctx(&env), spec).await.err(),
        Some(DriverError::CliNotFound)
    );
}
