//! The live agy session against a fake `agy` (`write_recording_cli`), its answers taken from
//! what agy 1.5.27 printed (`tests/fixtures/agy/live/`).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hub_platform::testing::{CliScript, read_recording, write_recording_cli};
use serde_json::{Value, json};
use tempfile::TempDir;

use super::super::Agy;
use super::super::tests::{INIT_RESULT, early_exit_agy, init_rule, recorded};
use crate::session::{
    AgentCtx, Choice, DriverError, Item, LiveSession, SessionDriver, SessionEvent, StartSpec,
};
use crate::{AgentEnv, AgentKind};

/// The session id the fixtures use.
const ID: &str = "5d0f3c2a-8b1e-4f6a-9c7d-2e4b6a8c0f13";

/// A temporary home folder, an empty `bin/` that is the whole PATH, and a working folder.
struct Fake {
    _dir: TempDir,
    home: PathBuf,
    bin: PathBuf,
    work: PathBuf,
}

impl Fake {
    fn new() -> Fake {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let bin = dir.path().join("bin");
        let work = dir.path().join("work");
        for d in [&home, &bin, &work] {
            std::fs::create_dir_all(d).unwrap();
        }
        Fake {
            _dir: dir,
            home,
            bin,
            work,
        }
    }

    fn env(&self) -> AgentEnv {
        AgentEnv {
            home: self.home.clone(),
            search_path: Some(self.bin.clone().into_os_string()),
        }
    }

    /// The working folder as the JSON parameters carry it.
    fn cwd(&self) -> String {
        self.work.to_string_lossy().into_owned()
    }

    /// Puts a fake `agy` in `bin/` that answers `initialize` as agy does, `session/new` and
    /// `session/load` with the fixtures, then by `rules`.
    fn agy(&self, rules: Vec<(String, Vec<String>)>) -> PathBuf {
        self.agy_with(CliScript {
            replies: self.rules(rules),
            ..CliScript::default()
        })
    }

    /// `rules` after the ones answering `initialize`, `session/new` and `session/load`.
    fn rules(&self, rules: Vec<(String, Vec<String>)>) -> Vec<(String, Vec<String>)> {
        let mut all = rules;
        all.push(init_rule(INIT_RESULT));
        all.push(on(
            "session/new",
            vec![result_of(&self.json("session_new.json"))],
        ));
        let mut load = self.jsonl("load_replay.jsonl");
        load.push(result_of(&self.json("session_load.json")));
        all.push(on("session/load", load));
        all
    }

    fn agy_with(&self, script: CliScript) -> PathBuf {
        write_recording_cli(&self.bin, Agy.executable(), &script).unwrap()
    }

    async fn start(&self, resume: Option<&str>) -> Result<Box<dyn LiveSession>, DriverError> {
        let env = self.env();
        let ctx = AgentCtx {
            env: &env,
            dir: None,
        };
        let spec = StartSpec {
            cwd: self.work.clone(),
            resume: resume.map(str::to_string),
        };
        driver().start(ctx, spec).await
    }

    /// A fixture of `tests/fixtures/agy/live/`, with `__CWD__` made the working folder.
    fn fixture(&self, name: &str) -> String {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/agy/live")
            .join(name);
        let text = std::fs::read_to_string(path).unwrap();
        let cwd = serde_json::to_string(&self.cwd()).unwrap();
        text.replace("__CWD__", &cwd[1..cwd.len() - 1])
    }

    fn json(&self, name: &str) -> Value {
        serde_json::from_str(&self.fixture(name)).unwrap()
    }

    /// The lines of a `.jsonl` fixture.
    fn jsonl(&self, name: &str) -> Vec<String> {
        self.fixture(name).lines().map(str::to_string).collect()
    }
}

fn driver() -> &'static dyn SessionDriver {
    Agy.sessions()
}

/// A rule answering lines that hold `"<method>"`.
fn on(method: &str, out: Vec<String>) -> (String, Vec<String>) {
    (format!("\"{method}\""), out)
}

/// A response to the line read, with `result`.
fn result_of(result: &Value) -> String {
    format!(r#"{{"jsonrpc":"2.0","id":{{{{id}}}},"result":{result}}}"#)
}

/// A response to the line read, with an error.
fn error_of(message: &str) -> String {
    format!(
        r#"{{"jsonrpc":"2.0","id":{{{{id}}}},"error":{{"code":-32603,"message":"{message}"}}}}"#
    )
}

/// Waits (up to 5 seconds) until the fake has read a line that `found` accepts; returns it.
async fn wait_sent(cli: &Path, found: impl Fn(&Value) -> bool) -> Value {
    let started = Instant::now();
    loop {
        if let Some(line) = recorded(cli).into_iter().find(|l| found(l)) {
            return line;
        }
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "not sent: {:?}",
            recorded(cli)
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The request with `method` the fake read.
fn request<'a>(sent: &'a [Value], method: &str) -> &'a Value {
    sent.iter()
        .find(|line| line["method"] == method)
        .unwrap_or_else(|| panic!("no {method} in {sent:?}"))
}

/// The refusal of the request `id`.
fn refusal(id: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "Method not found"}})
}

/// A request from agy that the Hub does not take.
fn read_file_request(id: &str) -> String {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "fs/read_text_file",
        "params": {"sessionId": ID, "path": "a.txt"},
    })
    .to_string()
}

fn choice(id: &str, name: &str) -> Choice {
    Choice {
        id: id.to_string(),
        name: name.to_string(),
    }
}

/// The `Ready` of the fixtures.
fn fixture_ready() -> SessionEvent {
    SessionEvent::Ready {
        agent_session_id: ID.to_string(),
        models: vec![
            choice("gemini-4-neon-high", "Gemini 4 Neon (High)"),
            choice("gemini-4-neon-xhigh", "Gemini 4 Neon (XHigh)"),
            choice("gemini-4-neon-medium", "Gemini 4 Neon (Medium)"),
        ],
        model: Some("gemini-4-neon-high".to_string()),
        modes: vec![
            choice("default", "Default"),
            choice("accept-edits", "Accept edits"),
            choice("auto", "Auto"),
            choice("plan", "Plan"),
        ],
        mode: Some("default".to_string()),
    }
}

#[tokio::test]
async fn live_start_new_session() {
    let fake = Fake::new();
    std::fs::write(fake.work.join("work-marker"), "").unwrap();
    let cli = fake.agy(vec![]);

    let mut live = fake.start(None).await.unwrap();

    let recording = read_recording(&cli).unwrap();
    assert_eq!(recording.args, vec!["acp".to_string()]);
    assert!(recording.cwd.join("work-marker").is_file());
    let sent = recorded(&cli);
    assert_eq!(sent[0]["method"], "initialize");
    assert_eq!(
        sent[0]["params"],
        json!({"protocolVersion": 1, "clientCapabilities": {}})
    );
    assert_eq!(sent[1]["method"], "session/new");
    assert_eq!(
        sent[1]["params"],
        json!({"cwd": fake.cwd(), "mcpServers": []})
    );
    assert_eq!(live.next_event().await, Some(fixture_ready()));
    assert_eq!(live.agent_session_id(), ID);
}

#[tokio::test]
async fn live_start_without_lists() {
    let fake = Fake::new();
    fake.agy_with(CliScript {
        replies: vec![
            init_rule(INIT_RESULT),
            on("session/new", vec![result_of(&json!({"sessionId": ID}))]),
        ],
        ..CliScript::default()
    });

    let mut live = fake.start(None).await.unwrap();
    assert_eq!(
        live.next_event().await,
        Some(SessionEvent::Ready {
            agent_session_id: ID.to_string(),
            models: vec![],
            model: None,
            modes: vec![],
            mode: None,
        })
    );
}

#[tokio::test]
async fn live_resume_replays_history_first() {
    let fake = Fake::new();
    let cli = fake.agy(vec![]);

    let mut live = fake.start(Some(ID)).await.unwrap();

    let sent = recorded(&cli);
    assert_eq!(
        request(&sent, "session/load")["params"],
        json!({"sessionId": ID, "cwd": fake.cwd(), "mcpServers": []})
    );
    assert_eq!(
        live.next_event().await,
        Some(SessionEvent::History {
            items: vec![
                Item::User {
                    text: "Read the file list of this folder and reply with one short sentence."
                        .to_string(),
                    sent: true,
                },
                Item::Tool {
                    title: "Get-ChildItem -Force | Select-Object Name, Mode, Length".to_string(),
                    ok: Some(true),
                    tool_call_id: Some("call_18229806172836025430".to_string()),
                },
                Item::Assistant {
                    text: "The folder is empty: no files or folders.".to_string(),
                    message_id: Some("m1".to_string()),
                },
            ]
        })
    );
    assert_eq!(live.next_event().await, Some(fixture_ready()));
    assert_eq!(live.agent_session_id(), ID);
}

#[tokio::test]
async fn live_resume_keeps_only_this_sessions_replay() {
    let fake = Fake::new();
    let other = json!({
        "jsonrpc": "2.0",
        "method": "session/update",
        "params": {
            "sessionId": "00000000-0000-0000-0000-000000000000",
            "update": {"sessionUpdate": "user_message_chunk", "content": {"type": "text", "text": "other"}},
        },
    })
    .to_string();
    let mut replay = vec![other];
    replay.extend(fake.jsonl("load_replay.jsonl"));
    replay.push(result_of(&json!({"sessionId": ID})));
    fake.agy(vec![on("session/load", replay)]);

    let mut live = fake.start(Some(ID)).await.unwrap();
    let Some(SessionEvent::History { items }) = live.next_event().await else {
        panic!("expected the history");
    };
    assert_eq!(items.len(), 3);
    assert!(
        !items
            .iter()
            .any(|item| matches!(item, Item::User { text, .. } if text == "other"))
    );
}

#[tokio::test]
async fn live_start_errors() {
    // No CLI.
    let fake = Fake::new();
    assert_eq!(fake.start(None).await.err(), Some(DriverError::CliNotFound));

    // `session/new` refused.
    let fake = Fake::new();
    fake.agy(vec![on("session/new", vec![error_of("no new")])]);
    assert_eq!(
        fake.start(None).await.err(),
        Some(DriverError::Protocol("no new".to_string()))
    );

    // `session/new` without a `sessionId`.
    let fake = Fake::new();
    fake.agy(vec![on(
        "session/new",
        vec![result_of(&json!({"modes": {}}))],
    )]);
    assert_eq!(
        fake.start(None).await.err(),
        Some(DriverError::Protocol(
            "session/new response has no sessionId".to_string()
        ))
    );

    // `session/load` refused.
    let fake = Fake::new();
    fake.agy(vec![on(
        "session/load",
        vec![error_of("Session not found")],
    )]);
    assert_eq!(
        fake.start(Some(ID)).await.err(),
        Some(DriverError::Protocol("Session not found".to_string()))
    );

    // An id that is not a UUID: agy is not run.
    let fake = Fake::new();
    let cli = fake.agy(vec![]);
    assert_eq!(
        fake.start(Some("../x")).await.err(),
        Some(DriverError::HistoryMissing)
    );
    assert!(read_recording(&cli).is_err());

    // agy ends before it answers.
    let fake = Fake::new();
    early_exit_agy(&fake.bin, true, 2);
    assert_eq!(
        fake.start(None).await.err(),
        Some(DriverError::Spawn("exit code 2: boom".to_string()))
    );
}

#[tokio::test]
async fn live_unknown_requests_get_method_not_found() {
    let fake = Fake::new();
    let new_session = vec![
        read_file_request("r1"),
        result_of(&fake.json("session_new.json")),
    ];
    let cli = fake.agy(vec![on("session/new", new_session)]);

    let mut live = fake.start(None).await.unwrap();
    assert_eq!(live.next_event().await, Some(fixture_ready()));
    wait_sent(&cli, |line| *line == refusal(json!("r1"))).await;
}
