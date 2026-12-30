//! The live Claude session against a fake `claude` (`write_recording_cli`), its answers taken
//! from what Claude Code 2.1.340 printed (`tests/fixtures/claude/live/`).

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hub_agent_base::adapters::testing::{
    plugin_switches, tree, with_two_pictures, write_project_settings,
};
use hub_agent_base::session::{
    AgentCtx, AgentMcpSpec, BackgroundItem, BackgroundKind, Choice, DriverError, HubCommand, Item,
    LiveSession, OptionRole, PluginSwitches, Prompt, Reply, SessionDriver, SessionEvent, StartSpec,
    StdioProcess, TodoEntry, TodoOp, TodoStatus, ToolKind, ToolTodos, Trigger, TurnEnd, Variables,
    fold, valid_session_id,
};
use hub_agent_base::{AgentEnv, AgentKind};
use hub_platform::testing::{CliScript, read_recording, write_recording_cli};
use serde_json::{Value, json};
use tempfile::TempDir;

use super::super::Claude;
use super::super::tests::{
    edit_item, fixture, fixture_in, picture_items, real_tempdir, session_file,
};
use super::super::transcript::transcript_items;
use super::{ChildEnv, ClaudeLive, Launch, args, child_env};

/// A temporary home folder, an empty `bin/` that is the whole PATH, and a working folder.
struct Fake {
    _dir: TempDir,
    home: PathBuf,
    bin: PathBuf,
    work: PathBuf,
}

impl Fake {
    fn new() -> Fake {
        let (dir, real) = real_tempdir();
        let home = real.join("home");
        let bin = real.join("bin");
        let work = real.join("work");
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

    /// The default account's folder.
    fn account(&self) -> PathBuf {
        self.home.join(".claude")
    }

    /// Puts a fake `claude` in `bin/` that answers `initialize` with the fixture, then by
    /// `replies`.
    fn claude(&self, replies: &[(&str, Vec<String>)]) -> PathBuf {
        let mut rules = vec![init_rule(&[])];
        rules.extend(
            replies
                .iter()
                .map(|(on, out)| (on.to_string(), out.clone())),
        );
        self.claude_with(CliScript {
            replies: rules,
            ..CliScript::default()
        })
    }

    /// The fake `claude` with `script`; a `get_context_usage` the script does not answer gets
    /// [`usage_rule`], a `get_settings` the effort `high`.
    fn claude_with(&self, mut script: CliScript) -> PathBuf {
        script.replies.push(usage_rule("claude-opus-5-5"));
        script
            .replies
            .push(settings_rule(ON_SETTINGS, json!("high")));
        write_recording_cli(&self.bin, Claude.executable(), &script).unwrap()
    }

    /// `start` with the default account.
    async fn start(&self, resume: Option<&str>) -> Result<Box<dyn LiveSession>, DriverError> {
        self.start_in(None, resume).await
    }

    async fn start_in(
        &self,
        dir: Option<&Path>,
        resume: Option<&str>,
    ) -> Result<Box<dyn LiveSession>, DriverError> {
        self.start_with(dir, resume, None).await
    }

    /// `start` given the Hub's MCP endpoint `agent_mcp`.
    async fn start_with(
        &self,
        dir: Option<&Path>,
        resume: Option<&str>,
        agent_mcp: Option<AgentMcpSpec>,
    ) -> Result<Box<dyn LiveSession>, DriverError> {
        self.start_spec(
            dir,
            StartSpec {
                agent_mcp,
                ..self.spec(resume)
            },
        )
        .await
    }

    fn spec(&self, resume: Option<&str>) -> StartSpec {
        StartSpec {
            cwd: self.work.clone(),
            resume: resume.map(str::to_string),
            agent_mcp: None,
            plugins: None,
            variables: Variables::default(),
        }
    }

    async fn start_spec(
        &self,
        dir: Option<&Path>,
        spec: StartSpec,
    ) -> Result<Box<dyn LiveSession>, DriverError> {
        let env = self.env();
        driver().start(AgentCtx { env: &env, dir }, spec).await
    }
}

fn driver() -> &'static dyn SessionDriver {
    Claude.sessions()
}

/// A fixture of `tests/fixtures/claude/live/`.
fn live_fixture(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/claude/live")
        .join(name);
    std::fs::read_to_string(path).unwrap()
}

/// A fixture holding one JSON value.
fn live_json(name: &str) -> Value {
    serde_json::from_str(&live_fixture(name)).unwrap()
}

/// `value` on one line, with the string `"__REQUEST__"` made the fake's `{{request_id}}`.
fn templated(value: &Value) -> String {
    value
        .to_string()
        .replace("\"__REQUEST__\"", "{{request_id}}")
}

/// The fixture's `initialize` answer, as one line the fake fills in.
fn init_answer() -> String {
    templated(&live_json("initialize.json"))
}

/// A rule answering `initialize`: `before`, then the fixture's answer.
fn init_rule(before: &[String]) -> (String, Vec<String>) {
    let mut out = before.to_vec();
    out.push(init_answer());
    ("\"initialize\"".to_string(), out)
}

/// A rule answering `initialize` with `response` as the answer.
fn init_rule_with(response: Value) -> (String, Vec<String>) {
    (
        "\"initialize\"".to_string(),
        vec![templated(
            &json!({"type": "control_response", "response": response}),
        )],
    )
}

/// A rule answering `get_context_usage` with `response` as the answer.
fn usage_answer_rule(response: Value) -> (String, Vec<String>) {
    let response = json!({
        "subtype": "success",
        "request_id": "__REQUEST__",
        "response": response,
    });
    (
        "\"get_context_usage\"".to_string(),
        vec![templated(
            &json!({"type": "control_response", "response": response}),
        )],
    )
}

/// A rule answering `get_context_usage` with the model id `model`, `total` tokens used of
/// `raw_max` (`maxTokens` is less, as the CLI's is, and not read).
fn usage_rule_with(model: &str, total: u64, raw_max: u64) -> (String, Vec<String>) {
    usage_answer_rule(json!({"model": model, "totalTokens": total,
                             "maxTokens": raw_max.saturating_sub(33000), "rawMaxTokens": raw_max}))
}

/// A rule answering `get_context_usage` with the model id `model`. `totalTokens` is read too,
/// but with no `rawMaxTokens` the start reports no usage.
fn usage_rule(model: &str) -> (String, Vec<String>) {
    let response = json!({
        "subtype": "success",
        "request_id": "__REQUEST__",
        "response": {"model": model, "totalTokens": 0, "maxTokens": 200000},
    });
    (
        "\"get_context_usage\"".to_string(),
        vec![templated(
            &json!({"type": "control_response", "response": response}),
        )],
    )
}

const ON_SETTINGS: &str = "\"get_settings\"";

/// A rule answering the `get_settings` that holds `on` with `effort` as the one in use, in the
/// shape Claude Code 2.1.358 answered; `effective` asks for another one, which is not read.
fn settings_rule(on: &str, effort: Value) -> (String, Vec<String>) {
    let response = json!({
        "effective": {"effortLevel": "max"},
        "applied": {"model": "claude-opus-5-5", "effort": effort},
    });
    (on.to_string(), vec![success_of(response)])
}

/// A success answer with `response`, as one line the fake fills in.
fn success_of(response: Value) -> String {
    templated(&json!({"type": "control_response", "response": {
        "subtype": "success", "request_id": "__REQUEST__", "response": response}}))
}

/// The efforts `ids`, by the names the Hub gives them.
fn efforts(ids: &[&str]) -> Vec<Choice> {
    ids.iter().map(|id| Choice::effort(id)).collect()
}

const ALL_EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

fn effort_changed(ids: &[&str], effort: Option<&str>) -> SessionEvent {
    SessionEvent::EffortChanged {
        efforts: efforts(ids),
        effort: effort.map(str::to_string),
    }
}

/// The lines the fake read so far, as JSON.
fn sent(cli: &Path) -> Vec<Value> {
    read_recording(cli)
        .unwrap()
        .stdin
        .iter()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// Waits (up to 5 seconds) until the fake has read a line that `found` accepts; returns it.
async fn wait_sent(cli: &Path, found: impl Fn(&Value) -> bool) -> Value {
    let started = Instant::now();
    loop {
        if let Some(line) = sent(cli).into_iter().find(|l| found(l)) {
            return line;
        }
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "not sent: {:?}",
            sent(cli)
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The control response the Hub wrote to the request `id`.
async fn response_to(cli: &Path, id: &str) -> Value {
    let line = wait_sent(cli, |l| {
        l["type"] == "control_response" && l["response"]["request_id"] == id
    })
    .await;
    line["response"].clone()
}

/// A control request line from the CLI.
fn cli_request(id: &str, request: Value) -> String {
    json!({"type": "control_request", "request_id": id, "request": request}).to_string()
}

const ID: &str = "0b5c1e1a-2f3d-4c5b-9a8e-7f6d5c4b3a21";

#[tokio::test]
async fn live_start_args_and_cwd() {
    let fake = Fake::new();
    std::fs::write(fake.work.join("work-marker"), "").unwrap();
    let cli = fake.claude(&[]);

    let live = fake.start(None).await.unwrap();
    let id = live.agent_session_id().to_string();
    assert!(valid_session_id(&id), "{id}");
    let recording = read_recording(&cli).unwrap();
    assert_eq!(
        recording.args,
        [
            "--output-format",
            "stream-json",
            "--verbose",
            "--permission-prompt-tool=stdio",
            "--permission-mode=auto",
            &format!("--session-id={id}"),
            "--settings",
            "{\"showThinkingSummaries\":true}",
            "--include-partial-messages",
            "--replay-user-messages",
            "--input-format",
            "stream-json",
        ]
    );
    assert!(
        recording.cwd.join("work-marker").is_file(),
        "{:?}",
        recording.cwd
    );
    drop(live);

    // Going on with a session.
    session_file(
        &fake.account(),
        &fake.work,
        ID,
        &fixture_in("compact.jsonl", &fake.work.to_string_lossy(), ID),
    );
    let live = fake.start(Some(ID)).await.unwrap();
    assert_eq!(live.agent_session_id(), ID);
    let args = read_recording(&cli).unwrap().args;
    assert!(args.contains(&format!("--resume={ID}")), "{args:?}");
    assert!(
        !args.iter().any(|a| a.starts_with("--session-id")),
        "{args:?}"
    );
    // The thinking summaries right after the session, before the partial messages.
    let at = args
        .iter()
        .position(|a| *a == format!("--resume={ID}"))
        .unwrap();
    assert_eq!(
        args[at + 1..at + 4],
        [
            "--settings",
            "{\"showThinkingSummaries\":true}",
            "--include-partial-messages"
        ],
        "{args:?}"
    );
}

#[tokio::test]
async fn live_start_env() {
    let fake = Fake::new();
    let cli = fake.claude(&[]);

    let live = fake.start(None).await.unwrap();
    let env = read_recording(&cli).unwrap().env;
    let get = |key: &str| env.get(key).map(String::as_str);
    assert_eq!(get("CLAUDE_CODE_ENTRYPOINT"), Some("local-agent"));
    assert_eq!(get("CLAUDE_AGENT_SDK_VERSION"), Some("0.2.190"));
    assert_eq!(get("CLAUDE_CODE_SDK_READS_SESSION_STATE"), Some("1"));
    assert_eq!(get("PWD").map(PathBuf::from), Some(fake.work.clone()));
    assert_eq!(get("CLAUDECODE"), None);
    assert_eq!(get("CLAUDE_AGENT_SDK_DERIVED_CLIENT_APP"), None);
    assert_eq!(get("CLAUDE_CONFIG_DIR"), None);
    drop(live);

    let other = fake.home.join(".claude-work");
    std::fs::create_dir_all(&other).unwrap();
    let live = fake.start_in(Some(&other), None).await.unwrap();
    let env = read_recording(&cli).unwrap().env;
    assert_eq!(
        env.get("CLAUDE_CONFIG_DIR").map(PathBuf::from),
        Some(other.clone())
    );
    drop(live);
}

/// What the agent gets of the Hub's MCP server is not for its environment, which every program it
/// runs can read.
#[tokio::test]
async fn live_start_env_has_no_agent_mcp() {
    let fake = Fake::new();
    let cli = fake.claude(&[]);
    let live = fake.start(None).await.unwrap();
    let without = read_recording(&cli).unwrap().env;
    drop(live);
    let mcp = agent_mcp(&fake.work.join("hub data"));
    let live = fake
        .start_with(None, None, Some(mcp.clone()))
        .await
        .unwrap();
    let with = read_recording(&cli).unwrap().env;
    drop(live);
    assert_eq!(with, without);
    let of_mcp = |value: &&String| value.contains(&mcp.key) || value.contains(&mcp.mcp_url);
    assert_eq!(with.values().find(of_mcp), None);
}

#[test]
fn child_env_follows_the_sdk() {
    let os = |pairs: &[(&str, &str)]| -> Vec<(OsString, OsString)> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).into(), (*v).into()))
            .collect()
    };
    let inherited = os(&[
        ("CLAUDECODE", "1"),
        ("CLAUDE_CODE_SDK_READS_SESSION_STATE", "0"),
        ("CLAUDE_AGENT_SDK_DERIVED_CLIENT_APP", "x"),
        ("PATH", "/bin"),
    ]);
    let cwd = Path::new("/w");
    let ChildEnv { set, remove } = child_env(&inherited, None, cwd);
    assert_eq!(
        set,
        os(&[
            ("CLAUDE_CODE_ENTRYPOINT", "local-agent"),
            ("CLAUDE_AGENT_SDK_VERSION", "0.2.190"),
            ("PWD", "/w"),
        ])
    );
    let removed: Vec<&str> = remove.iter().map(|k| k.to_str().unwrap()).collect();
    assert_eq!(
        removed,
        [
            "CLAUDECODE",
            "CLAUDE_AGENT_SDK_DERIVED_CLIENT_APP",
            "CLAUDE_CONFIG_DIR"
        ]
    );

    // Already set in another case: kept. Not set: `1`. Another account: its folder.
    let inherited = os(&[("claude_code_sdk_reads_session_state", "0")]);
    let env = child_env(&inherited, Some(Path::new("/acc")), cwd);
    assert!(
        !env.set
            .iter()
            .any(|(k, _)| k == "CLAUDE_CODE_SDK_READS_SESSION_STATE")
    );
    assert!(
        env.set
            .contains(&("CLAUDE_CONFIG_DIR".into(), "/acc".into()))
    );
    assert!(!env.remove.iter().any(|k| k == "CLAUDE_CONFIG_DIR"));
    let env = child_env(&[], None, cwd);
    assert!(
        env.set
            .contains(&("CLAUDE_CODE_SDK_READS_SESSION_STATE".into(), "1".into()))
    );
}

/// The `Ready` the fixture's `initialize` answer gives.
fn fixture_models() -> Vec<Choice> {
    live_json("initialize.json")["response"]["response"]["models"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| Choice {
            id: m["value"].as_str().unwrap().to_string(),
            name: m["displayName"].as_str().unwrap().to_string(),
        })
        .collect()
}

fn modes() -> Vec<Choice> {
    [
        ("default", "Ask before edits"),
        ("acceptEdits", "Accept edits"),
        ("plan", "Plan"),
        ("dontAsk", "Don't ask"),
        ("auto", "Auto"),
    ]
    .iter()
    .map(|(id, name)| Choice {
        id: id.to_string(),
        name: name.to_string(),
    })
    .collect()
}

#[tokio::test]
async fn live_start_reads_initialize() {
    let fake = Fake::new();
    let cli = fake.claude(&[]);

    let mut live = fake.start(None).await.unwrap();
    let id = live.agent_session_id().to_string();
    let models = fixture_models();
    assert!(models.len() > 1);
    assert_eq!(
        live.next_event().await,
        Some(SessionEvent::Ready {
            agent_session_id: id,
            models,
            model: Some("opus".to_string()),
            modes: modes(),
            mode: Some("default".to_string()),
            efforts: efforts(&ALL_EFFORTS),
            effort: Some("high".to_string()),
        })
    );
    let init = &sent(&cli)[0];
    assert_eq!(init["type"], "control_request");
    assert_eq!(
        init["request"],
        json!({"subtype": "initialize",
               "hooks": {"Stop": [{"matcher": null, "hookCallbackIds": ["hook_0"]}]}})
    );
    let request_id = init["request_id"].as_str().unwrap();
    let (n, hex) = request_id
        .strip_prefix("req_")
        .and_then(|r| r.split_once('_'))
        .unwrap();
    assert_eq!(n, "1");
    assert!(
        hex.len() == 8 && hex.bytes().all(|b| b.is_ascii_hexdigit()),
        "{request_id}"
    );
}

#[test]
fn pick_model_names_the_id_by_an_offered_model() {
    let model = |value: &str, resolved: &str| super::Model {
        value: value.to_string(),
        name: value.to_string(),
        resolved: Some(resolved.to_string()),
        efforts: vec![],
    };
    let models = [
        model("default", "claude-opus-5-5"),
        model("opus", "claude-opus-5-5"),
        model("sonnet", "claude-sonnet-5-5"),
    ];
    // The first offered model other than `default` standing for the id.
    assert_eq!(super::pick_model(&models, "claude-opus-5-5"), "opus");
    assert_eq!(super::pick_model(&models, "claude-sonnet-5-5"), "sonnet");
    // Only `default` stands for it.
    let only_default = [model("default", "claude-opus-5-5")];
    assert_eq!(
        super::pick_model(&only_default, "claude-opus-5-5"),
        "default"
    );
    // Nothing offered stands for it: the id as it is.
    assert_eq!(super::pick_model(&models, "x-model-1"), "x-model-1");
}

/// The model of the first event, a `Ready`.
async fn ready_model(live: &mut Box<dyn LiveSession>) -> Option<String> {
    match live.next_event().await {
        Some(SessionEvent::Ready { model, .. }) => model,
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn live_start_model_comes_from_get_context_usage() {
    for (id, want) in [
        ("claude-opus-5-5", "opus"),
        ("claude-sonnet-5-5", "sonnet"),
        ("x-model-1", "x-model-1"),
    ] {
        let fake = Fake::new();
        let cli = fake.claude_with(CliScript {
            replies: vec![init_rule(&[]), usage_rule(id)],
            ..CliScript::default()
        });
        let mut live = fake.start(None).await.unwrap();
        assert_eq!(ready_model(&mut live).await.as_deref(), Some(want), "{id}");
        let request = &sent(&cli)[1];
        assert_eq!(request["request"], json!({"subtype": "get_context_usage"}));
    }
}

#[cfg(windows)]
fn early_exit_claude(bin: &Path, boom: bool, code: i32) {
    // `>&2 echo boom`, not `echo boom 1>&2`: cmd prints the space before the redirection too.
    let say = if boom { ">&2 echo boom\r\n" } else { "" };
    let text = format!("@echo off\r\n{say}exit /b {code}\r\n");
    std::fs::write(bin.join(format!("{}.cmd", Claude.executable())), text).unwrap();
}

#[cfg(unix)]
fn early_exit_claude(bin: &Path, boom: bool, code: i32) {
    use std::io::Write;
    use std::process::Stdio;
    let say = if boom { "echo boom >&2\n" } else { "" };
    let text = format!("#!/bin/sh\n{say}exit {code}\n");
    // Written by a `sh` of its own, never opened for writing in this process: a child another
    // test thread starts meanwhile would hold it open, and running it would fail (ETXTBSY).
    let mut child = std::process::Command::new("/bin/sh")
        .args(["-c", "cat > \"$1\" && chmod 755 \"$1\"", "sh"])
        .arg(bin.join(Claude.executable()))
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(text.as_bytes()).unwrap();
    drop(stdin);
    assert!(child.wait().unwrap().success());
}

#[tokio::test]
async fn live_start_errors() {
    let fake = Fake::new();
    assert_eq!(fake.start(None).await.err(), Some(DriverError::CliNotFound));

    fake.claude_with(CliScript {
        replies: vec![init_rule_with(
            json!({"subtype": "error", "request_id": "__REQUEST__", "error": "x"}),
        )],
        ..CliScript::default()
    });
    assert_eq!(
        fake.start(None).await.err(),
        Some(DriverError::Protocol("x".to_string()))
    );

    fake.claude_with(CliScript {
        replies: vec![init_rule_with(
            json!({"subtype": "success", "request_id": "__REQUEST__", "response": {}}),
        )],
        ..CliScript::default()
    });
    assert_eq!(
        fake.start(None).await.err(),
        Some(DriverError::Protocol(
            "initialize response has no models".to_string()
        ))
    );

    let fake = Fake::new();
    early_exit_claude(&fake.bin, true, 3);
    assert_eq!(
        fake.start(None).await.err(),
        Some(DriverError::Spawn("exit code 3: boom".to_string()))
    );

    let fake = Fake::new();
    early_exit_claude(&fake.bin, false, 0);
    assert_eq!(
        fake.start(None).await.err(),
        Some(DriverError::Spawn("exit code 0".to_string()))
    );
}

#[tokio::test]
async fn live_unknown_control_requests_get_an_error() {
    let fake = Fake::new();
    let unknown = cli_request("u1", json!({"subtype": "x_future_subtype"}));
    let cli = fake.claude_with(CliScript {
        replies: vec![init_rule(&[unknown])],
        ..CliScript::default()
    });

    let _live = fake.start(None).await.unwrap();
    assert_eq!(
        response_to(&cli, "u1").await,
        json!({
            "subtype": "error",
            "request_id": "u1",
            "error": "Unsupported control request subtype: x_future_subtype",
        })
    );
}

#[tokio::test]
async fn live_known_control_requests_answer_like_the_sdk() {
    let fake = Fake::new();
    let before = [
        cli_request(
            "h1",
            json!({"subtype": "hook_callback", "callback_id": "hook_1", "input": {}}),
        ),
        cli_request(
            "m1",
            json!({"subtype": "mcp_message", "server_name": "s",
                   "message": {"jsonrpc": "2.0", "id": 5, "method": "tools/list"}}),
        ),
        cli_request(
            "m2",
            json!({"subtype": "mcp_message", "message": {"jsonrpc": "2.0", "id": 6}}),
        ),
        cli_request("m3", json!({"subtype": "mcp_message", "server_name": "s"})),
    ];
    let cli = fake.claude_with(CliScript {
        replies: vec![init_rule(&before)],
        ..CliScript::default()
    });

    let _live = fake.start(None).await.unwrap();
    assert_eq!(
        response_to(&cli, "h1").await,
        json!({"subtype": "error", "request_id": "h1",
               "error": "No hook callback found for ID: hook_1"})
    );
    assert_eq!(
        response_to(&cli, "m1").await,
        json!({"subtype": "success", "request_id": "m1", "response": {"mcp_response": {
            "jsonrpc": "2.0", "id": 5,
            "error": {"code": -32601, "message": "Server 's' not found"},
        }}})
    );
    for id in ["m2", "m3"] {
        assert_eq!(
            response_to(&cli, id).await,
            json!({"subtype": "error", "request_id": id,
                   "error": "Missing server_name or message for MCP request"})
        );
    }
}

#[tokio::test]
async fn live_stop_hook_is_answered_at_once() {
    let fake = Fake::new();
    let hook = |id: &str| {
        cli_request(
            id,
            json!({"subtype": "hook_callback", "callback_id": "hook_0",
                   "input": {"hook_event_name": "Stop", "session_crons": []},
                   "tool_use_id": null}),
        )
    };
    let result = json!({"type": "result", "subtype": "success", "is_error": false}).to_string();
    let cli = claude_on(
        &fake,
        vec![
            ("go.".to_string(), vec![hook("h1"), result]),
            ("only.".to_string(), vec![hook("h2")]),
            (
                "bare.".to_string(),
                vec![cli_request(
                    "h3",
                    json!({"subtype": "hook_callback", "callback_id": "hook_0"}),
                )],
            ),
        ],
    );
    let mut live = started(&fake).await;

    // In a turn, before its `result`.
    live.prompt(&Prompt::from("go.")).await.unwrap();
    assert_eq!(
        turn(&mut live).await,
        [
            SessionEvent::TurnStarted {},
            SessionEvent::TurnEnded(TurnEnd::Done)
        ]
    );
    assert_eq!(
        response_to(&cli, "h1").await,
        json!({"subtype": "success", "request_id": "h1", "response": {}})
    );

    // Nothing after it: answered without waiting for another line.
    for (prompt, id) in [("only.", "h2"), ("bare.", "h3")] {
        live.prompt(&Prompt::from(prompt)).await.unwrap();
        assert_eq!(live.next_event().await, Some(SessionEvent::TurnStarted {}));
        no_event(&mut live).await;
        assert_eq!(
            response_to(&cli, id).await,
            json!({"subtype": "success", "request_id": id, "response": {}})
        );
    }
}

#[tokio::test]
async fn live_resume_sends_history_first() {
    // The second: a manual compaction, its `/compact` bubble and its item (PRD-21).
    for name in ["compact.jsonl", "compact_manual.jsonl"] {
        let fake = Fake::new();
        let cli = fake.claude(&[]);
        let content = fixture_in(name, &fake.work.to_string_lossy(), ID);
        session_file(&fake.account(), &fake.work, ID, &content);

        let mut live = fake.start(Some(ID)).await.unwrap();
        let items = transcript_items(&content);
        assert!(
            items
                .iter()
                .any(|item| matches!(item, Item::Compaction { state: None, .. })),
            "{name}: {items:?}"
        );
        assert_eq!(
            live.next_event().await,
            Some(SessionEvent::History { items }),
            "{name}"
        );
        match live.next_event().await {
            Some(SessionEvent::Ready {
                agent_session_id, ..
            }) => assert_eq!(agent_session_id, ID),
            other => panic!("{other:?}"),
        }
        drop(live);
        drop(cli);
    }

    // No record, or an id that is not one: the CLI is not run.
    for (id, why) in [
        ("1c6d2f2b-3e4f-4d6c-8b9f-8e7d6c5b4a32", "no record"),
        ("../x", "bad id"),
    ] {
        let fake = Fake::new();
        let cli = fake.claude(&[]);
        assert_eq!(
            fake.start(Some(id)).await.err(),
            Some(DriverError::HistoryMissing),
            "{why}"
        );
        assert_eq!(
            read_recording(&cli).unwrap_err().kind(),
            std::io::ErrorKind::NotFound,
            "{why}"
        );
    }
}

/// The lines of a `.jsonl` fixture.
fn live_lines(name: &str) -> Vec<String> {
    live_fixture(name).lines().map(str::to_string).collect()
}

/// A rule printing `lines` when the fake reads a user message.
fn on_prompt(lines: Vec<String>) -> (&'static str, Vec<String>) {
    ("\"type\":\"user\"", lines)
}

/// Events until (and with) the first `TurnEnded`.
async fn turn(live: &mut Box<dyn LiveSession>) -> Vec<SessionEvent> {
    let mut events = Vec::new();
    loop {
        let event = live.next_event().await.expect("an event");
        let end = matches!(event, SessionEvent::TurnEnded(_));
        events.push(event);
        if end {
            return events;
        }
    }
}

/// Starts and takes the `Ready`.
async fn started(fake: &Fake) -> Box<dyn LiveSession> {
    let mut live = fake.start(None).await.unwrap();
    assert!(matches!(
        live.next_event().await,
        Some(SessionEvent::Ready { .. })
    ));
    live
}

/// Events until `Exited`, which is last; then `None` for good.
async fn until_exited(live: &mut Box<dyn LiveSession>) -> Vec<SessionEvent> {
    let mut events = Vec::new();
    loop {
        let event = live.next_event().await.expect("an event before None");
        let end = matches!(event, SessionEvent::Exited { .. });
        events.push(event);
        if end {
            assert_eq!(live.next_event().await, None);
            assert_eq!(live.next_event().await, None);
            return events;
        }
    }
}

#[tokio::test]
async fn live_prompt_writes_a_user_line() {
    let fake = Fake::new();
    let cli = fake.claude(&[]);
    let mut live = started(&fake).await;

    live.prompt(&Prompt::from("hi")).await.unwrap();
    let line = wait_sent(&cli, |l| l["type"] == "user").await;
    assert_eq!(
        line,
        json!({"type": "user", "message": {"role": "user", "content": "hi"},
               "parent_tool_use_id": null, "session_id": "default"})
    );
    assert_eq!(live.next_event().await, Some(SessionEvent::TurnStarted {}));

    live.kill();
    until_exited(&mut live).await;
    assert_eq!(
        live.prompt(&Prompt::from("again")).await,
        Err(DriverError::Exited)
    );
}

#[tokio::test]
async fn live_turn_maps_stream_to_events() {
    let fake = Fake::new();
    let lines = live_lines("turn_tool.jsonl");
    fake.claude(&[on_prompt(lines.clone())]);
    let mut live = started(&fake).await;

    live.prompt(&Prompt::from(
        "Run the shell command `git init hub-fixture-repo`",
    ))
    .await
    .unwrap();
    let events = turn(&mut live).await;

    // What the fixture holds: the second message's id and text, the tool call.
    let parsed: Vec<Value> = lines
        .iter()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let starts: Vec<&str> = parsed
        .iter()
        .filter(|l| l["event"]["type"] == "message_start")
        .map(|l| l["event"]["message"]["id"].as_str().unwrap())
        .collect();
    let text: String = parsed
        .iter()
        .filter(|l| l["type"] == "assistant")
        .flat_map(|l| l["message"]["content"].as_array().unwrap().clone())
        .filter(|b| b["type"] == "text")
        .map(|b| b["text"].as_str().unwrap().to_string())
        .collect();
    assert!(text.contains("hub-fixture-repo"), "{text}");
    let tool = parsed
        .iter()
        .filter(|l| l["type"] == "assistant")
        .flat_map(|l| l["message"]["content"].as_array().unwrap().clone())
        .find(|b| b["type"] == "tool_use")
        .unwrap();
    let output = parsed
        .iter()
        .filter(|l| l["type"] == "user")
        .flat_map(|l| l["message"]["content"].as_array().unwrap().clone())
        .find(|b| b["type"] == "tool_result")
        .unwrap()["content"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        output.starts_with("Initialized empty Git repository"),
        "{output}"
    );

    let mut it = events.iter();
    assert_eq!(it.next(), Some(&SessionEvent::TurnStarted {}));
    assert_eq!(
        it.next(),
        Some(&SessionEvent::ToolCall {
            tool_call_id: tool["id"].as_str().unwrap().to_string(),
            title: "Run git init hub-fixture-repo".to_string(),
            kind: Some(ToolKind::Execute),
            target: Some("git init hub-fixture-repo".to_string()),
            input: Some(serde_json::to_string_pretty(&tool["input"]).unwrap()),
            diff: None,
            todos: None,
            picture: None,
            truncated: false,
        })
    );
    assert_eq!(
        it.next(),
        Some(&SessionEvent::ToolResult {
            tool_call_id: tool["id"].as_str().unwrap().to_string(),
            ok: true,
            output: Some(output.to_string()),
            diff: None,
            title: None,
            kind: None,
            target: None,
            todos: None,
            picture: None,
            truncated: false,
        })
    );
    let mut joined = String::new();
    let mut rest = Vec::new();
    for event in it {
        match event {
            SessionEvent::Text { message_id, delta } => {
                assert_eq!(message_id, starts[1]);
                joined.push_str(delta);
            }
            other => rest.push(other.clone()),
        }
    }
    // The whole text of the `assistant` message is not sent again.
    assert_eq!(joined, text);
    assert_eq!(rest, [SessionEvent::TurnEnded(TurnEnd::Done)]);
}

/// A message of a sub-agent.
fn subagent(message: Value) -> String {
    let mut message = message;
    message["parent_tool_use_id"] = json!("toolu_parent");
    message.to_string()
}

#[tokio::test]
async fn live_turn_streams_thinking() {
    let fake = Fake::new();
    let lines = live_lines("turn_thinking.jsonl");
    fake.claude(&[on_prompt(lines.clone())]);
    let mut live = started(&fake).await;

    live.prompt(&Prompt::from("Think carefully")).await.unwrap();
    let events = turn(&mut live).await;

    // What the fixture holds: each message's id, and the pieces of thinking of each, in order.
    let mut expected: Vec<(String, String)> = Vec::new();
    let mut current = None;
    for line in &lines {
        let line: Value = serde_json::from_str(line).unwrap();
        let event = &line["event"];
        if event["type"] == "message_start" {
            current = Some(event["message"]["id"].as_str().unwrap().to_string());
        }
        if event["type"] == "content_block_delta" && event["delta"]["type"] == "thinking_delta" {
            let id = current.clone().unwrap();
            let piece = event["delta"]["thinking"].as_str().unwrap();
            match expected.iter_mut().find(|(i, _)| *i == id) {
                Some((_, text)) => text.push_str(piece),
                None => expected.push((id, piece.to_string())),
            }
        }
    }
    expected.retain(|(_, text)| !text.is_empty());
    assert!(!expected.is_empty(), "the fixture has no thinking text");

    let mut got: Vec<(String, String)> = Vec::new();
    for event in &events {
        if let SessionEvent::Thinking { message_id, delta } = event {
            assert!(!delta.is_empty(), "{events:?}");
            match got.iter_mut().find(|(i, _)| i == message_id) {
                Some((_, text)) => text.push_str(delta),
                None => got.push((message_id.clone(), delta.clone())),
            }
        }
    }
    assert_eq!(got, expected);

    // Every thinking comes before the first text.
    let first_text = events
        .iter()
        .position(|e| matches!(e, SessionEvent::Text { .. }))
        .expect("a text");
    let last_thinking = events
        .iter()
        .rposition(|e| matches!(e, SessionEvent::Thinking { .. }))
        .unwrap();
    assert!(last_thinking < first_text, "{events:?}");

    let thinking: Vec<Item> = fold(&events)
        .into_iter()
        .filter(|item| matches!(item, Item::Thinking { .. }))
        .collect();
    assert_eq!(thinking.len(), 1, "{thinking:?}");
    assert!(
        matches!(&thinking[0], Item::Thinking { text, .. } if !text.is_empty()),
        "{thinking:?}"
    );
}

#[tokio::test]
async fn live_subagent_messages_are_skipped() {
    let fake = Fake::new();
    let lines = vec![
        subagent(
            json!({"type": "stream_event", "event": {"type": "message_start",
                        "message": {"id": "msg_sub"}}}),
        ),
        subagent(
            json!({"type": "stream_event", "event": {"type": "content_block_delta",
                        "delta": {"type": "text_delta", "text": "sub text"}}}),
        ),
        subagent(
            json!({"type": "stream_event", "event": {"type": "content_block_delta",
                        "delta": {"type": "thinking_delta", "thinking": "sub thinking"}}}),
        ),
        subagent(json!({"type": "assistant", "message": {"content": [
            {"type": "tool_use", "id": "toolu_sub", "name": "Read", "input": {"file_path": "a"}},
        ]}})),
        subagent(json!({"type": "user", "message": {"content": [
            {"type": "tool_result", "tool_use_id": "toolu_sub", "content": "x"},
        ]}})),
        json!({"type": "result", "subtype": "success", "is_error": false, "result": ""})
            .to_string(),
    ];
    fake.claude(&[on_prompt(lines)]);
    let mut live = started(&fake).await;

    live.prompt(&Prompt::from("go")).await.unwrap();
    assert_eq!(
        turn(&mut live).await,
        [
            SessionEvent::TurnStarted {},
            SessionEvent::TurnEnded(TurnEnd::Done)
        ]
    );
}

#[tokio::test]
async fn live_error_results() {
    let fake = Fake::new();
    let cases = [
        (
            json!({"subtype": "error_during_execution", "errors": [" a ", "", 3, "b"],
                   "result": "r"}),
            "a; b",
        ),
        (
            json!({"subtype": "error_max_turns", "errors": " one "}),
            "one",
        ),
        (
            json!({"subtype": "success", "errors": [], "result": "  API Error: 500  "}),
            "API Error: 500",
        ),
        (
            json!({"subtype": "error_max_turns", "errors": [" "], "result": " "}),
            "error_max_turns",
        ),
        (
            json!({"subtype": "success", "result": "", "api_error_status": 529}),
            "API error (HTTP 529)",
        ),
        (json!({"subtype": "success"}), "unknown error"),
    ];
    let rules: Vec<(String, Vec<String>)> = cases
        .iter()
        .enumerate()
        .map(|(i, (result, _))| {
            let mut line = result.clone();
            line["type"] = json!("result");
            line["is_error"] = json!(true);
            (format!("case{i}."), vec![line.to_string()])
        })
        .collect();
    let mut all = vec![init_rule(&[])];
    all.extend(rules);
    fake.claude_with(CliScript {
        replies: all,
        ..CliScript::default()
    });
    let mut live = started(&fake).await;

    for (i, (_, expected)) in cases.iter().enumerate() {
        live.prompt(&Prompt::from(format!("case{i}.").as_str()))
            .await
            .unwrap();
        assert_eq!(
            turn(&mut live).await,
            [
                SessionEvent::TurnStarted {},
                SessionEvent::TurnEnded(TurnEnd::Error {
                    message: expected.to_string()
                })
            ],
            "case {i}"
        );
    }
}

/// An `init` message naming `model`.
fn init_message(model: &str) -> String {
    json!({"type": "system", "subtype": "init", "model": model, "session_id": "s"}).to_string()
}

#[tokio::test]
async fn live_init_model_maps_back_to_its_value() {
    let fake = Fake::new();
    let models = live_json("initialize.json")["response"]["response"]["models"].clone();
    let resolved_of = |value: &str| -> String {
        models
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["value"] == value)
            .unwrap()["resolvedModel"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let result = json!({"type": "result", "subtype": "success", "is_error": false}).to_string();
    let rules: Vec<(String, Vec<String>)> = [
        ("same.", resolved_of("default")),
        ("other.", resolved_of("sonnet")),
        ("unknown.", "x-model-1".to_string()),
        ("again.", "x-model-1".to_string()),
    ]
    .into_iter()
    .map(|(on, model)| (on.to_string(), vec![init_message(&model), result.clone()]))
    .collect();
    let mut all = vec![init_rule(&[])];
    all.extend(rules);
    fake.claude_with(CliScript {
        replies: all,
        ..CliScript::default()
    });
    let mut live = started(&fake).await;

    let changes = async |live: &mut Box<dyn LiveSession>, prompt: &str| -> Vec<SessionEvent> {
        live.prompt(&Prompt::from(prompt)).await.unwrap();
        turn(live)
            .await
            .into_iter()
            .filter(|e| matches!(e, SessionEvent::ModelChanged { .. }))
            .collect()
    };
    assert_eq!(changes(&mut live, "same.").await, []);
    assert_eq!(
        changes(&mut live, "other.").await,
        [SessionEvent::ModelChanged {
            model: "sonnet".to_string()
        }]
    );
    assert_eq!(
        changes(&mut live, "unknown.").await,
        [SessionEvent::ModelChanged {
            model: "x-model-1".to_string()
        }]
    );
    assert_eq!(changes(&mut live, "again.").await, []);
}

#[tokio::test]
async fn live_exit_is_the_last_event() {
    for (code, reason) in [(1, Some("exit code 1: bad".to_string())), (0, None)] {
        let fake = Fake::new();
        let mut rules = vec![init_rule(&[])];
        let (on, lines) = on_prompt(live_lines("turn_tool.jsonl"));
        rules.push((on.to_string(), lines));
        fake.claude_with(CliScript {
            stderr: vec!["bad".to_string()],
            replies: rules,
            exit_code: code,
            ..CliScript::default()
        });
        let mut live = started(&fake).await;

        live.prompt(&Prompt::from("go")).await.unwrap();
        let events = turn(&mut live).await;
        assert_eq!(events.last(), Some(&SessionEvent::TurnEnded(TurnEnd::Done)));
        live.close().await;
        assert_eq!(
            until_exited(&mut live).await,
            [SessionEvent::Exited { reason }],
            "exit code {code}"
        );
    }
}

/// A `can_use_tool` fixture with its `request_id` set to `id`.
fn can_use_tool(name: &str, id: &str) -> Value {
    let mut line = live_json(name);
    line["request_id"] = json!(id);
    line
}

/// The Bash `can_use_tool` of the fixture with one more suggestion, written by hand (Claude
/// Code 2.1.340 offered one for that command).
fn bash_request(id: &str, extra: &[Value]) -> Value {
    let mut line = can_use_tool("can_use_tool_bash.json", id);
    let list = line["request"]["permission_suggestions"]
        .as_array_mut()
        .unwrap();
    list.extend(extra.iter().cloned());
    line
}

/// A fake `claude` that prints `lines[i].1` on reading a prompt with `lines[i].0`.
fn claude_on(fake: &Fake, rules: Vec<(String, Vec<String>)>) -> PathBuf {
    let mut all = vec![init_rule(&[])];
    all.extend(rules);
    fake.claude_with(CliScript {
        replies: all,
        ..CliScript::default()
    })
}

/// Sends `prompt` and returns the events up to and with the first request.
async fn prompt_until_request(
    live: &mut Box<dyn LiveSession>,
    prompt: &str,
) -> hub_agent_base::session::Request {
    live.prompt(&Prompt::from(prompt)).await.unwrap();
    loop {
        match live.next_event().await.expect("an event") {
            SessionEvent::Request(request) => return request,
            SessionEvent::TurnStarted {} => {}
            other => panic!("{other:?}"),
        }
    }
}

/// Closes the session, reads to its end, and returns the control responses it wrote.
async fn responses_after_close(live: &mut Box<dyn LiveSession>, cli: &Path) -> Vec<Value> {
    live.close().await;
    until_exited(live).await;
    sent(cli)
        .into_iter()
        .filter(|l| l["type"] == "control_response")
        .map(|l| l["response"].clone())
        .collect()
}

fn opt(id: &str, label: &str, role: Option<OptionRole>) -> hub_agent_base::session::RequestOption {
    hub_agent_base::session::RequestOption {
        id: id.to_string(),
        label: label.to_string(),
        role,
    }
}

const OTHER_DIR: &str = "/srv/other";

#[tokio::test]
async fn live_permission_request_options() {
    let fake = Fake::new();
    let extra = json!({"type": "addDirectories", "directories": [OTHER_DIR]});
    let mode = json!({"type": "setMode", "mode": "acceptEdits", "destination": "session"});
    let line = bash_request("p1", &[extra, mode]);
    claude_on(&fake, vec![("go.".to_string(), vec![line.to_string()])]);
    let mut live = started(&fake).await;

    let request = prompt_until_request(&mut live, "go.").await;
    assert_eq!(
        request,
        hub_agent_base::session::Request {
            request_id: "p1".to_string(),
            kind: hub_agent_base::session::RequestKind::Permission,
            title: "Run git init hub-fixture-repo".to_string(),
            body: None,
            options: vec![
                opt("allow", "Allow once", Some(OptionRole::Once)),
                opt(
                    "s0",
                    "Always allow Bash(git init *)",
                    Some(OptionRole::Always)
                ),
                opt(
                    "s1",
                    &format!("Always allow {OTHER_DIR}"),
                    Some(OptionRole::Always)
                ),
                opt(
                    "s2",
                    "Always allow mode acceptEdits",
                    Some(OptionRole::Always)
                ),
                opt("deny", "Deny", None),
            ],
            questions: vec![],
        }
    );
}

#[tokio::test]
async fn live_answers_permission_requests() {
    let fake = Fake::new();
    let extra = [
        json!({"type": "addDirectories", "directories": [OTHER_DIR]}),
        // No mode: the SDK cannot send it, so the answer has no `updatedPermissions`.
        json!({"type": "setMode", "destination": "session"}),
    ];
    let rules = ["allow", "s0", "s1", "s2", "deny"]
        .iter()
        .map(|case| {
            let line = bash_request(&format!("p-{case}"), &extra);
            (format!("{case}."), vec![line.to_string()])
        })
        .collect();
    let cli = claude_on(&fake, rules);
    let mut live = started(&fake).await;
    let input = live_json("can_use_tool_bash.json")["request"]["input"].clone();

    let mut expected = Vec::new();
    for (case, label, response) in [
        (
            "allow",
            "Allow once",
            json!({"behavior": "allow", "updatedInput": input}),
        ),
        (
            "s0",
            "Always allow Bash(git init *)",
            json!({"behavior": "allow", "updatedInput": input, "updatedPermissions": [
                {"type": "addRules", "rules": [{"toolName": "Bash", "ruleContent": "git init *"}],
                 "behavior": "allow", "destination": "localSettings"}]}),
        ),
        (
            "s1",
            "Always allow /srv/other",
            json!({"behavior": "allow", "updatedInput": input, "updatedPermissions": [
                {"type": "addDirectories", "directories": [OTHER_DIR],
                 "destination": "session"}]}),
        ),
        (
            "s2",
            "Always allow mode ",
            json!({"behavior": "allow", "updatedInput": input}),
        ),
        (
            "deny",
            "Deny",
            json!({"behavior": "deny", "message": "The user denied this."}),
        ),
    ] {
        let id = format!("p-{case}");
        let request = prompt_until_request(&mut live, &format!("{case}.")).await;
        assert_eq!(request.request_id, id);
        live.answer(
            &id,
            hub_agent_base::session::Answer::Option {
                option_id: case.to_string(),
            },
        )
        .await
        .unwrap();
        assert_eq!(
            live.next_event().await,
            Some(SessionEvent::RequestClosed {
                request_id: id.clone(),
                outcome: hub_agent_base::session::RequestOutcome::Answered,
                label: Some(label.to_string()),
                by: None,
            })
        );
        assert_eq!(response_to(&cli, &id).await["response"], response, "{case}");
        expected.push(json!({"subtype": "success", "request_id": id, "response": response}));
    }

    // An id that is not waiting: refused, nothing written.
    assert!(matches!(
        live.answer(
            "p-allow",
            hub_agent_base::session::Answer::Option {
                option_id: "allow".to_string()
            }
        )
        .await,
        Err(DriverError::Protocol(_))
    ));
    assert_eq!(responses_after_close(&mut live, &cli).await, expected);
}

/// An answer to a question request.
fn answers(pairs: &[(&str, &[&str])]) -> hub_agent_base::session::Answer {
    own_answers(pairs, &[])
}

/// An answer to a question request with the person's own words for some.
fn own_answers(pairs: &[(&str, &[&str])], own: &[(&str, &str)]) -> hub_agent_base::session::Answer {
    hub_agent_base::session::Answer::Answers {
        own: own
            .iter()
            .map(|(q, text)| (q.to_string(), text.to_string()))
            .collect(),
        answers: pairs
            .iter()
            .map(|(q, ids)| (q.to_string(), ids.iter().map(|i| i.to_string()).collect()))
            .collect(),
    }
}

#[tokio::test]
async fn live_answers_questions() {
    let fake = Fake::new();
    let one = can_use_tool("ask_user_question.json", "q1");
    let mut two = can_use_tool("ask_user_question.json", "q2");
    two["request"]["input"]["questions"] = json!([
        {"question": "Which?", "header": "H", "multiSelect": true,
         "options": [{"label": "A", "description": ""}, {"label": "B", "description": ""}]},
        {"question": "Size?", "header": "S",
         "options": [{"label": "S", "description": ""}, {"label": "L", "description": ""}]},
    ]);
    let cli = claude_on(
        &fake,
        vec![
            ("one.".to_string(), vec![one.to_string()]),
            ("two.".to_string(), vec![two.to_string()]),
        ],
    );
    let mut live = started(&fake).await;

    let input = &one["request"]["input"];
    let question = &input["questions"][0];
    let text = question["question"].as_str().unwrap();
    let labels: Vec<&str> = question["options"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["label"].as_str().unwrap())
        .collect();
    let request = prompt_until_request(&mut live, "one.").await;
    assert_eq!(
        request,
        hub_agent_base::session::Request {
            request_id: "q1".to_string(),
            kind: hub_agent_base::session::RequestKind::Question,
            title: super::super::tool_title::tool_title("AskUserQuestion", input),
            body: None,
            options: vec![],
            questions: vec![hub_agent_base::session::Question {
                id: "0".to_string(),
                text: text.to_string(),
                options: labels
                    .iter()
                    .enumerate()
                    .map(|(j, l)| opt(&j.to_string(), l, None))
                    .collect(),
                multi: false,
                own: true,
            }],
        }
    );
    live.answer("q1", answers(&[("0", &["1"])])).await.unwrap();
    assert_eq!(
        live.next_event().await,
        Some(SessionEvent::RequestClosed {
            request_id: "q1".to_string(),
            outcome: hub_agent_base::session::RequestOutcome::Answered,
            label: Some(labels[1].to_string()),
            by: None,
        })
    );
    assert_eq!(
        response_to(&cli, "q1").await["response"],
        json!({"behavior": "allow", "updatedInput": {
            "questions": input["questions"], "answers": {text: labels[1]}}})
    );

    let request = prompt_until_request(&mut live, "two.").await;
    assert!(request.questions[0].multi);
    assert!(!request.questions[1].multi);
    live.answer("q2", answers(&[("0", &["0", "1"]), ("1", &["1"])]))
        .await
        .unwrap();
    assert_eq!(
        live.next_event().await,
        Some(SessionEvent::RequestClosed {
            request_id: "q2".to_string(),
            outcome: hub_agent_base::session::RequestOutcome::Answered,
            label: Some("A, B; L".to_string()),
            by: None,
        })
    );
    assert_eq!(
        response_to(&cli, "q2").await["response"],
        json!({"behavior": "allow", "updatedInput": {
            "questions": two["request"]["input"]["questions"],
            "answers": {"Which?": "A, B", "Size?": "L"}}})
    );

    prompt_until_request(&mut live, "two.").await;
    let typed = own_answers(&[("0", &["1"]), ("1", &[])], &[("0", " C, D "), ("1", "M")]);
    live.answer("q2", typed).await.unwrap();
    assert_eq!(
        live.next_event().await,
        Some(SessionEvent::RequestClosed {
            request_id: "q2".to_string(),
            outcome: hub_agent_base::session::RequestOutcome::Answered,
            label: Some("B,  C, D ; M".to_string()),
            by: None,
        })
    );
    let sent = responses_after_close(&mut live, &cli).await;
    assert_eq!(
        sent.last().unwrap()["response"],
        json!({"behavior": "allow", "updatedInput": {
            "questions": two["request"]["input"]["questions"],
            "answers": {"Which?": "B,  C, D ", "Size?": "M"}}})
    );
}

#[tokio::test]
async fn live_refuses_requests() {
    let fake = Fake::new();
    let mut asks = Vec::new();
    for (name, fixture) in [
        ("bash", "can_use_tool_bash.json"),
        ("question", "ask_user_question.json"),
        ("plan", "exit_plan_mode.json"),
    ] {
        let mut main = can_use_tool(fixture, name);
        main["request"].as_object_mut().unwrap().remove("agent_id");
        let mut sub = can_use_tool(fixture, &format!("sub-{name}"));
        sub["request"]["agent_id"] = json!("a1b2c3");
        asks.push((
            name.to_string(),
            main,
            "The user sent a new message instead of answering.",
        ));
        asks.push((
            format!("sub-{name}"),
            sub,
            "The user did not allow this and replied: Why \"this\"?",
        ));
    }
    let rules = asks
        .iter()
        .map(|(id, line, _)| (format!("<{id}>"), vec![line.to_string()]))
        .collect();
    let cli = claude_on(&fake, rules);
    let mut live = started(&fake).await;

    for (id, _, message) in &asks {
        prompt_until_request(&mut live, &format!("<{id}>")).await;
        live.refuse(id, "Why \"this\"?").await.unwrap();
        assert_eq!(
            live.next_event().await,
            Some(SessionEvent::RequestClosed {
                request_id: id.clone(),
                outcome: hub_agent_base::session::RequestOutcome::Answered,
                label: Some("Replied".to_string()),
                by: None,
            })
        );
        assert_eq!(
            response_to(&cli, id).await["response"],
            json!({"behavior": "deny", "message": message}),
            "{id}"
        );
        assert!(matches!(
            live.refuse(id, "again").await,
            Err(DriverError::Protocol(_))
        ));
    }
    assert_eq!(
        responses_after_close(&mut live, &cli).await.len(),
        asks.len()
    );
}

#[tokio::test]
async fn live_plan_requests() {
    let fake = Fake::new();
    let rules = ["allow", "deny"]
        .iter()
        .map(|case| {
            let line = can_use_tool("exit_plan_mode.json", &format!("plan-{case}"));
            (format!("{case}."), vec![line.to_string()])
        })
        .collect();
    let cli = claude_on(&fake, rules);
    let mut live = started(&fake).await;
    let input = live_json("exit_plan_mode.json")["request"]["input"].clone();

    for (case, label, response) in [
        (
            "allow",
            "Approve",
            json!({"behavior": "allow", "updatedInput": input}),
        ),
        (
            "deny",
            "Keep planning",
            json!({"behavior": "deny", "message": "The user wants to keep planning."}),
        ),
    ] {
        let id = format!("plan-{case}");
        let request = prompt_until_request(&mut live, &format!("{case}.")).await;
        assert_eq!(
            request,
            hub_agent_base::session::Request {
                request_id: id.clone(),
                kind: hub_agent_base::session::RequestKind::Plan,
                title: super::super::tool_title::tool_title("ExitPlanMode", &input),
                body: Some(input["plan"].as_str().unwrap().to_string()),
                options: vec![
                    opt("allow", "Approve", Some(OptionRole::Once)),
                    opt("deny", "Keep planning", None)
                ],
                questions: vec![],
            }
        );
        live.answer(
            &id,
            hub_agent_base::session::Answer::Option {
                option_id: case.to_string(),
            },
        )
        .await
        .unwrap();
        assert_eq!(
            live.next_event().await,
            Some(SessionEvent::RequestClosed {
                request_id: id.clone(),
                outcome: hub_agent_base::session::RequestOutcome::Answered,
                label: Some(label.to_string()),
                by: None,
            })
        );
        assert_eq!(response_to(&cli, &id).await["response"], response, "{case}");
    }
}

#[tokio::test]
async fn live_cancelled_requests() {
    let fake = Fake::new();
    let line = bash_request("c1", &[]);
    let cancel = json!({"type": "control_cancel_request", "request_id": "c1"});
    let cli = claude_on(
        &fake,
        vec![(
            "go.".to_string(),
            vec![line.to_string(), cancel.to_string()],
        )],
    );
    let mut live = started(&fake).await;

    let request = prompt_until_request(&mut live, "go.").await;
    assert_eq!(request.request_id, "c1");
    assert_eq!(
        live.next_event().await,
        Some(SessionEvent::RequestClosed {
            request_id: "c1".to_string(),
            outcome: hub_agent_base::session::RequestOutcome::Cancelled,
            label: None,
            by: None,
        })
    );
    assert!(matches!(
        live.answer(
            "c1",
            hub_agent_base::session::Answer::Option {
                option_id: "allow".to_string()
            }
        )
        .await,
        Err(DriverError::Protocol(_))
    ));
    assert_eq!(
        responses_after_close(&mut live, &cli).await,
        Vec::<Value>::new()
    );
}

/// The lines of a fixture with the control response's id made the fake's `{{request_id}}`.
fn answering(lines: &[String], recorded_id: &str) -> Vec<String> {
    lines
        .iter()
        .map(|l| l.replace(&format!("\"{recorded_id}\""), "{{request_id}}"))
        .collect()
}

/// The request id of the first control response in `lines`.
fn response_id(lines: &[String]) -> String {
    lines
        .iter()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .find(|l| l["type"] == "control_response")
        .unwrap()["response"]["request_id"]
        .as_str()
        .unwrap()
        .to_string()
}

const ON_INTERRUPT: &str = "\"subtype\":\"interrupt\"";

#[tokio::test]
async fn live_interrupt_replies_like_the_sdk() {
    // A permission request waits; the CLI cancels it itself (Claude Code 2.1.340).
    let fake = Fake::new();
    let lines = live_lines("interrupt_pending.jsonl");
    let waiting: Value = serde_json::from_str(&lines[0]).unwrap();
    let waiting_id = waiting["request_id"].as_str().unwrap().to_string();
    let after = answering(&lines[1..], &response_id(&lines));
    let cli = claude_on(
        &fake,
        vec![
            ("go.".to_string(), vec![lines[0].clone()]),
            (ON_INTERRUPT.to_string(), after),
        ],
    );
    let mut live = started(&fake).await;

    let request = prompt_until_request(&mut live, "go.").await;
    assert_eq!(request.request_id, waiting_id);
    let mut reply = live.interrupt().await.unwrap();
    let sent_interrupt = wait_sent(&cli, |l| l["request"]["subtype"] == "interrupt").await;
    assert_eq!(sent_interrupt["type"], "control_request");
    assert_eq!(
        live.next_event().await,
        Some(SessionEvent::RequestClosed {
            request_id: waiting_id.clone(),
            outcome: hub_agent_base::session::RequestOutcome::Cancelled,
            label: None,
            by: None,
        })
    );
    assert!(reply.try_recv().is_err(), "answered before it was read");
    let rest = turn(&mut live).await;
    assert_eq!(reply.try_recv(), Ok(Ok(())));
    assert_eq!(
        rest.last(),
        Some(&SessionEvent::TurnEnded(TurnEnd::Interrupted))
    );
    // No answer to the request that was waiting.
    assert_eq!(
        responses_after_close(&mut live, &cli).await,
        Vec::<Value>::new()
    );
    let requests: Vec<Value> = sent(&cli)
        .into_iter()
        .filter(|l| l["type"] == "control_request")
        .map(|l| l["request"].clone())
        .collect();
    assert_eq!(
        requests,
        [
            json!({"subtype": "initialize",
                   "hooks": {"Stop": [{"matcher": null, "hookCallbackIds": ["hook_0"]}]}}),
            json!({"subtype": "get_context_usage"}),
            json!({"subtype": "get_settings"}),
            json!({"subtype": "interrupt"})
        ]
    );

    // Interrupted while text streams: the error `result` is an interrupted turn.
    let fake = Fake::new();
    let lines = live_lines("interrupted.jsonl");
    let delta = json!({"type": "stream_event", "parent_tool_use_id": null, "event": {
        "type": "content_block_delta", "delta": {"type": "text_delta", "text": "1\n"}}});
    claude_on(
        &fake,
        vec![
            ("count.".to_string(), vec![delta.to_string()]),
            (
                ON_INTERRUPT.to_string(),
                answering(&lines, &response_id(&lines)),
            ),
        ],
    );
    let mut live = started(&fake).await;
    live.prompt(&Prompt::from("count.")).await.unwrap();
    assert_eq!(live.next_event().await, Some(SessionEvent::TurnStarted {}));
    assert!(matches!(
        live.next_event().await,
        Some(SessionEvent::Text { .. })
    ));
    let mut reply = live.interrupt().await.unwrap();
    assert_eq!(
        turn(&mut live).await.last(),
        Some(&SessionEvent::TurnEnded(TurnEnd::Interrupted))
    );
    assert_eq!(reply.try_recv(), Ok(Ok(())));

    // Refused: the error is the reply.
    let fake = Fake::new();
    let refused = json!({"type": "control_response", "response": {
        "subtype": "error", "request_id": "__REQUEST__", "error": "cannot"}});
    let result = json!({"type": "result", "subtype": "success", "is_error": false});
    claude_on(
        &fake,
        vec![
            ("count.".to_string(), vec![delta.to_string()]),
            (
                ON_INTERRUPT.to_string(),
                vec![templated(&refused), result.to_string()],
            ),
        ],
    );
    let mut live = started(&fake).await;
    live.prompt(&Prompt::from("count.")).await.unwrap();
    assert_eq!(live.next_event().await, Some(SessionEvent::TurnStarted {}));
    assert!(matches!(
        live.next_event().await,
        Some(SessionEvent::Text { .. })
    ));
    let mut reply = live.interrupt().await.unwrap();
    assert_eq!(
        turn(&mut live).await,
        [SessionEvent::TurnEnded(TurnEnd::Interrupted)]
    );
    assert_eq!(
        reply.try_recv(),
        Ok(Err(DriverError::Rejected("cannot".to_string())))
    );

    // The CLI ends first: the sender is dropped.
    let fake = Fake::new();
    fake.claude(&[]);
    let mut live = started(&fake).await;
    let reply = live.interrupt().await.unwrap();
    live.close().await;
    until_exited(&mut live).await;
    assert!(reply.await.is_err());
}

#[tokio::test]
async fn live_switches_reply_through_next_event() {
    for (subtype, key, event) in [
        (
            "set_model",
            "model",
            (|v: &str| SessionEvent::ModelChanged {
                model: v.to_string(),
            }) as fn(&str) -> SessionEvent,
        ),
        ("set_permission_mode", "mode", |v: &str| {
            SessionEvent::ModeChanged {
                mode: v.to_string(),
            }
        }),
    ] {
        let fake = Fake::new();
        let ok = json!({"type": "control_response", "response": {
            "subtype": "success", "request_id": "__REQUEST__", "response": {}}});
        let refused = json!({"type": "control_response", "response": {
            "subtype": "error", "request_id": "__REQUEST__", "error": "nope"}});
        let cli = claude_on(
            &fake,
            vec![
                ("\"sonnet\"".to_string(), vec![templated(&ok)]),
                ("\"plan\"".to_string(), vec![templated(&ok)]),
                ("\"bad\"".to_string(), vec![templated(&refused)]),
            ],
        );
        let mut live = started(&fake).await;
        let switch = async |live: &mut Box<dyn LiveSession>, value: &str| {
            if subtype == "set_model" {
                live.set_model(value).await
            } else {
                live.set_mode(value).await
            }
        };
        let good = if subtype == "set_model" {
            "sonnet"
        } else {
            "plan"
        };

        let mut reply = switch(&mut live, good).await.unwrap();
        let line = wait_sent(&cli, |l| l["request"]["subtype"] == subtype).await;
        assert_eq!(line["request"], json!({"subtype": subtype, key: good}));
        assert_eq!(live.next_event().await, Some(event(good)));
        if subtype == "set_model" {
            // Answered only once the effort is known.
            for effort in [None, Some("high")] {
                assert!(reply.try_recv().is_err());
                let changed = effort_changed(&ALL_EFFORTS, effort);
                assert_eq!(live.next_event().await, Some(changed));
            }
        }
        assert_eq!(reply.try_recv(), Ok(Ok(())), "{subtype}");

        let reply = switch(&mut live, "bad").await.unwrap();
        let gone = switch(&mut live, "unanswered").await.unwrap();
        live.close().await;
        assert_eq!(
            until_exited(&mut live).await,
            [SessionEvent::Exited { reason: None }],
            "{subtype}"
        );
        assert_eq!(
            reply.await,
            Ok(Err(DriverError::Rejected("nope".to_string())))
        );
        assert!(gone.await.is_err(), "{subtype}");
    }
}

#[tokio::test]
async fn live_start_without_an_effort() {
    let error = templated(&json!({"type": "control_response", "response": {
        "subtype": "error", "request_id": "__REQUEST__", "error": "Unsupported"}}));
    let silent = (ON_SETTINGS.to_string(), vec![]);
    let cases = [
        // The model has none, whatever the settings say.
        (
            "claude-haiku-4-5-20251001",
            settings_rule(ON_SETTINGS, json!("high")),
            vec![],
        ),
        // Not one of the models offered.
        (
            "x-model-1",
            settings_rule(ON_SETTINGS, json!("high")),
            vec![],
        ),
        // Not known.
        (
            "claude-opus-5-5",
            settings_rule(ON_SETTINGS, Value::Null),
            efforts(&ALL_EFFORTS),
        ),
        (
            "claude-opus-5-5",
            (ON_SETTINGS.to_string(), vec![error]),
            efforts(&ALL_EFFORTS),
        ),
        ("claude-opus-5-5", silent, efforts(&ALL_EFFORTS)),
    ];
    for (model, rule, offered) in cases {
        let fake = Fake::new();
        fake.claude_with(CliScript {
            replies: vec![init_rule(&[]), usage_rule(model), rule.clone()],
            ..CliScript::default()
        });
        let mut live = fake.start(None).await.unwrap();
        match live.next_event().await {
            Some(SessionEvent::Ready {
                efforts, effort, ..
            }) => assert_eq!((efforts, effort), (offered, None), "{model} {rule:?}"),
            other => panic!("{other:?}"),
        }
    }
}

#[tokio::test]
async fn live_set_model_with_settings_that_are_never_told() {
    let fake = Fake::new();
    claude_on(
        &fake,
        vec![
            ("\"set_model\"".to_string(), vec![success_of(json!({}))]),
            (ON_SETTINGS.to_string(), vec![]),
        ],
    );
    let mut live = started(&fake).await;
    let mut reply = live.set_model("sonnet").await.unwrap();
    assert_eq!(
        live.next_event().await,
        Some(SessionEvent::ModelChanged {
            model: "sonnet".to_string()
        })
    );
    assert_eq!(reply.try_recv(), Ok(Ok(())));
}

/// The rules of a session whose `apply_flag_settings` is answered with success and the
/// `get_settings` after it (`req_5_`) with `effort`.
fn effort_rules(effort: Value) -> Vec<(String, Vec<String>)> {
    vec![
        (
            "\"apply_flag_settings\"".to_string(),
            vec![success_of(json!({}))],
        ),
        settings_rule("\"req_5_", effort),
    ]
}

#[tokio::test]
async fn live_set_effort_is_read_back() {
    let fake = Fake::new();
    let cli = claude_on(&fake, effort_rules(json!("low")));
    let mut live = started(&fake).await;
    let mut reply = live.set_effort("low").await.unwrap();
    let line = wait_sent(&cli, |l| l["request"]["subtype"] == "apply_flag_settings").await;
    assert_eq!(
        line["request"],
        json!({"subtype": "apply_flag_settings", "settings": {"effortLevel": "low"}})
    );
    assert!(reply.try_recv().is_err(), "answered before it was read");
    assert_eq!(
        live.next_event().await,
        Some(effort_changed(&ALL_EFFORTS, Some("low")))
    );
    assert_eq!(reply.try_recv(), Ok(Ok(())));
}

#[tokio::test]
async fn live_set_effort_not_taken() {
    let rejected = |why: &str| Err(DriverError::Rejected(why.to_string()));
    // Answered with success, but the effort stays: nothing changed, so no event.
    let fake = Fake::new();
    claude_on(&fake, effort_rules(json!("high")));
    let mut live = started(&fake).await;
    let reply = live.set_effort("low").await.unwrap();
    assert_eq!(
        answer_of(&mut live, reply).await,
        rejected("Claude Code didn't take the effort low")
    );

    // Another one than asked for is in use.
    let fake = Fake::new();
    claude_on(&fake, effort_rules(json!("medium")));
    let mut live = started(&fake).await;
    let mut reply = live.set_effort("low").await.unwrap();
    assert_eq!(
        live.next_event().await,
        Some(effort_changed(&ALL_EFFORTS, Some("medium")))
    );
    assert_eq!(
        reply.try_recv(),
        Ok(rejected("Claude Code didn't take the effort low"))
    );

    // Refused.
    let fake = Fake::new();
    let refused = json!({"type": "control_response", "response": {
        "subtype": "error", "request_id": "__REQUEST__", "error": "nope"}});
    claude_on(
        &fake,
        vec![(
            "\"apply_flag_settings\"".to_string(),
            vec![templated(&refused)],
        )],
    );
    let mut live = started(&fake).await;
    let reply = live.set_effort("low").await.unwrap();
    assert_eq!(answer_of(&mut live, reply).await, rejected("nope"));
}

#[tokio::test]
async fn live_set_effort_during_a_turn() {
    let fake = Fake::new();
    let result = json!({"type": "result", "subtype": "success", "is_error": false});
    let mut rules = effort_rules(json!("low"));
    // The turn ends only after the switch.
    rules[1].1.push(result.to_string());
    let cli = claude_on(&fake, rules);
    let mut live = started(&fake).await;
    live.prompt(&Prompt::from("go")).await.unwrap();
    let mut reply = live.set_effort("low").await.unwrap();
    assert_eq!(
        turn(&mut live).await,
        [
            SessionEvent::TurnStarted {},
            effort_changed(&ALL_EFFORTS, Some("low")),
            SessionEvent::TurnEnded(TurnEnd::Done),
        ]
    );
    assert_eq!(reply.try_recv(), Ok(Ok(())));
    assert!(!control_subtypes(&cli).contains(&"interrupt".to_string()));
}

#[tokio::test]
async fn live_another_model_has_its_own_efforts() {
    const PLAIN: &str = "claude-haiku-4-5-20251001";
    let fake = Fake::new();
    let result = json!({"type": "result", "subtype": "success", "is_error": false});
    let cli = claude_on(
        &fake,
        vec![
            ("\"set_model\"".to_string(), vec![success_of(json!({}))]),
            (
                "\"type\":\"user\"".to_string(),
                vec![init_message("claude-sonnet-5-5"), result.to_string()],
            ),
            settings_rule("\"req_6_", json!("medium")),
        ],
    );
    let mut live = started(&fake).await;

    // Picked: one without an effort, though the settings still name one.
    drop(live.set_model(PLAIN).await.unwrap());
    assert_eq!(
        live.next_event().await,
        Some(SessionEvent::ModelChanged {
            model: PLAIN.to_string()
        })
    );
    assert_eq!(live.next_event().await, Some(effort_changed(&[], None)));
    no_event(&mut live).await;

    // Another one named by a turn's `init`: asked again.
    live.prompt(&Prompt::from("go")).await.unwrap();
    let mut events = turn(&mut live).await;
    events.push(live.next_event().await.unwrap());
    assert_eq!(
        events,
        [
            SessionEvent::TurnStarted {},
            SessionEvent::ModelChanged {
                model: "sonnet".to_string()
            },
            effort_changed(&ALL_EFFORTS, None),
            SessionEvent::TurnEnded(TurnEnd::Done),
            effort_changed(&ALL_EFFORTS, Some("medium")),
        ]
    );
    let asked = control_subtypes(&cli);
    assert_eq!(asked.iter().filter(|s| *s == "get_settings").count(), 3);
}

#[tokio::test]
async fn live_set_model_without_models() {
    let fake = Fake::new();
    let mut answer = live_json("initialize.json");
    answer["response"]["response"]["models"] = json!([]);
    let cli = fake.claude_with(CliScript {
        replies: vec![("\"initialize\"".to_string(), vec![templated(&answer)])],
        ..CliScript::default()
    });
    let mut live = fake.start(None).await.unwrap();
    match live.next_event().await {
        Some(SessionEvent::Ready { models, .. }) => assert_eq!(models, []),
        other => panic!("{other:?}"),
    }

    assert_eq!(
        live.set_model("x").await.err(),
        Some(DriverError::Rejected(
            "Claude Code doesn't support switching models".to_string()
        ))
    );
    live.close().await;
    until_exited(&mut live).await;
    // What the start asks, no switch.
    assert_eq!(
        control_subtypes(&cli),
        ["initialize", "get_context_usage", "get_settings"]
    );
}

#[tokio::test]
async fn live_agent_mode_changes() {
    // Claude Code 2.1.340 says so itself: a `system` `status` with `permissionMode`, also
    // when approving the plan leaves plan mode.
    let fake = Fake::new();
    let lines = live_lines("plan_mode.jsonl");
    let at = lines
        .iter()
        .position(|l| l.contains("\"can_use_tool\""))
        .unwrap();
    let result = json!({"type": "result", "subtype": "success", "is_error": false});
    let mut after = lines[at + 1..].to_vec();
    after.push(result.to_string());
    claude_on(
        &fake,
        vec![
            ("plan.".to_string(), lines[..=at].to_vec()),
            ("\"behavior\":\"allow\"".to_string(), after),
        ],
    );
    let mut live = started(&fake).await;

    live.prompt(&Prompt::from("plan.")).await.unwrap();
    let mut events = Vec::new();
    let request_id = loop {
        let event = live.next_event().await.unwrap();
        if let SessionEvent::Request(request) = &event {
            break request.request_id.clone();
        }
        events.push(event);
    };
    assert_eq!(
        events,
        [
            SessionEvent::TurnStarted {},
            SessionEvent::ModeChanged {
                mode: "plan".to_string()
            }
        ]
    );
    live.answer(
        &request_id,
        hub_agent_base::session::Answer::Option {
            option_id: "allow".to_string(),
        },
    )
    .await
    .unwrap();
    let rest = turn(&mut live).await;
    assert_eq!(
        rest[1..],
        [
            SessionEvent::ModeChanged {
                mode: "default".to_string()
            },
            SessionEvent::TurnEnded(TurnEnd::Done)
        ]
    );
}

/// Asserts no event comes within a second (the title read after a turn has had its time).
async fn no_event(live: &mut Box<dyn LiveSession>) {
    let got = tokio::time::timeout(Duration::from_secs(1), live.next_event()).await;
    assert!(got.is_err(), "{got:?}");
}

/// One prompt and its turn: `TurnStarted`, then `TurnEnded(Done)`.
async fn one_turn(live: &mut Box<dyn LiveSession>) {
    live.prompt(&Prompt::from("go.")).await.unwrap();
    assert_eq!(
        turn(live).await,
        [
            SessionEvent::TurnStarted {},
            SessionEvent::TurnEnded(TurnEnd::Done)
        ]
    );
}

#[tokio::test]
async fn live_title_after_each_turn() {
    let result = json!({"type": "result", "subtype": "success", "is_error": false});
    let fake = Fake::new();
    claude_on(&fake, vec![("go.".to_string(), vec![result.to_string()])]);
    let mut live = started(&fake).await;
    let id = live.agent_session_id().to_string();
    let row = |value: Value| super::super::tests::line(value);
    let user = row(json!({"type": "user", "sessionId": id, "cwd": fake.work,
                          "message": {"role": "user", "content": "First prompt"}}));

    // No file yet: no title, no error.
    one_turn(&mut live).await;
    no_event(&mut live).await;

    // Only the first prompt: not a title of the agent's.
    let path = session_file(&fake.account(), &fake.work, &id, &user);
    one_turn(&mut live).await;
    no_event(&mut live).await;

    // Claude's own title.
    let ai = row(json!({"type": "ai-title", "aiTitle": "A", "sessionId": id}));
    std::fs::write(&path, format!("{user}{ai}")).unwrap();
    one_turn(&mut live).await;
    assert_eq!(
        live.next_event().await,
        Some(SessionEvent::Title {
            title: "A".to_string(),
            by_user: false,
        })
    );

    // The same title again: nothing.
    one_turn(&mut live).await;
    no_event(&mut live).await;

    // The user's `/rename` comes first.
    let custom = row(json!({"type": "custom-title", "customTitle": "C", "sessionId": id}));
    std::fs::write(&path, format!("{user}{ai}{custom}")).unwrap();
    one_turn(&mut live).await;
    assert_eq!(
        live.next_event().await,
        Some(SessionEvent::Title {
            title: "C".to_string(),
            by_user: true,
        })
    );

    // Claude names it "X"; then the user renames it to the same "X": sent again, now as the
    // user's own; once more, nothing.
    let ai_x = row(json!({"type": "ai-title", "aiTitle": "X", "sessionId": id}));
    std::fs::write(&path, format!("{user}{ai_x}")).unwrap();
    one_turn(&mut live).await;
    assert_eq!(
        live.next_event().await,
        Some(SessionEvent::Title {
            title: "X".to_string(),
            by_user: false,
        })
    );
    let custom_x = row(json!({"type": "custom-title", "customTitle": "X", "sessionId": id}));
    std::fs::write(&path, format!("{user}{ai_x}{custom_x}")).unwrap();
    one_turn(&mut live).await;
    assert_eq!(
        live.next_event().await,
        Some(SessionEvent::Title {
            title: "X".to_string(),
            by_user: true,
        })
    );
    // Once more, nothing: a title read after a turn comes before the next turn's events, so
    // the turn after that one shows none was sent.
    one_turn(&mut live).await;
    one_turn(&mut live).await;
}

const ON_RENAME: &str = "\"rename_session\"";

/// Claude Code 2.1.346's answers to `rename_session` (`rename_session.jsonl`): when idle (its
/// `session_title_changed`, then success), during a turn (the same), and for another session's
/// id (an error); each with its request id made the fake's `{{request_id}}`.
fn rename_answers() -> [Vec<String>; 3] {
    let lines = live_lines("rename_session.jsonl");
    [
        answering(&lines[0..2], "req_2"),
        answering(&lines[2..4], "req_3"),
        answering(&lines[4..5], "req_4"),
    ]
}

/// Runs `next_event` until `reply` is answered (up to 5 seconds) and returns the answer;
/// fails on any event meanwhile.
async fn answer_of(live: &mut Box<dyn LiveSession>, mut reply: Reply) -> Result<(), DriverError> {
    let wait = async {
        tokio::select! {
            event = live.next_event() => panic!("unexpected {event:?}"),
            answer = &mut reply => answer.expect("the reply was dropped"),
        }
    };
    tokio::time::timeout(Duration::from_secs(5), wait)
        .await
        .expect("an answer in time")
}

#[tokio::test]
async fn live_rename_sends_rename_session() {
    let fake = Fake::new();
    let [idle, _, _] = rename_answers();
    let cli = claude_on(&fake, vec![(ON_RENAME.to_string(), idle)]);
    let mut live = started(&fake).await;
    let id = live.agent_session_id().to_string();

    let reply = live.rename("PRD-30 調查").await.unwrap().expect("a reply");
    let line = wait_sent(&cli, |l| l["request"]["subtype"] == "rename_session").await;
    assert_eq!(
        line,
        json!({"type": "control_request", "request_id": line["request_id"], "request": {
            "subtype": "rename_session", "title": "PRD-30 調查", "source": "host", "session_id": id}})
    );
    assert!(line["request_id"].is_string());
    // `next_event` reads the answer and hands out nothing: `session_title_changed` is skipped.
    assert_eq!(answer_of(&mut live, reply).await, Ok(()));
}

#[tokio::test]
async fn live_rename_error_is_rejected() {
    let fake = Fake::new();
    let [_, _, refused] = rename_answers();
    claude_on(&fake, vec![(ON_RENAME.to_string(), refused)]);
    let mut live = started(&fake).await;

    let reply = live.rename("錯的 id").await.unwrap().expect("a reply");
    assert_eq!(
        answer_of(&mut live, reply).await,
        Err(DriverError::Rejected(
            "session_id is not the current session".to_string()
        ))
    );
}

#[tokio::test]
async fn live_rename_during_a_turn() {
    let fake = Fake::new();
    let [_, during, _] = rename_answers();
    let result = json!({"type": "result", "subtype": "success", "is_error": false});
    let mut answer = during;
    answer.push(result.to_string());
    // The prompt starts a turn that ends only after the rename was answered.
    let cli = claude_on(
        &fake,
        vec![("go.".to_string(), vec![]), (ON_RENAME.to_string(), answer)],
    );
    let mut live = started(&fake).await;

    live.prompt(&Prompt::from("go.")).await.unwrap();
    wait_sent(&cli, |l| l["type"] == "user").await;
    let mut reply = live
        .rename("一輪進行中改名")
        .await
        .unwrap()
        .expect("a reply");
    assert_eq!(
        turn(&mut live).await,
        [
            SessionEvent::TurnStarted {},
            SessionEvent::TurnEnded(TurnEnd::Done)
        ]
    );
    assert_eq!(reply.try_recv(), Ok(Ok(())));
    assert!(
        sent(&cli)
            .iter()
            .all(|l| l["request"]["subtype"] != "interrupt"),
        "an interrupt was sent"
    );
}

#[tokio::test]
async fn live_rename_after_exit() {
    // The CLI ends before it answers: the reply's sender is dropped.
    let fake = Fake::new();
    claude_on(&fake, vec![]);
    let mut live = started(&fake).await;
    let reply = live.rename("N").await.unwrap().expect("a reply");
    live.close().await;
    assert_eq!(
        until_exited(&mut live).await,
        [SessionEvent::Exited { reason: None }]
    );
    assert!(reply.await.is_err());

    // Once it has ended.
    assert_eq!(live.rename("N").await.err(), Some(DriverError::Exited));
}

#[tokio::test]
async fn live_close_then_kill_takes_the_whole_group() {
    let fake = Fake::new();
    let cli = fake.claude_with(CliScript {
        replies: vec![init_rule(&[])],
        grandchild: true,
        stay_after_eof: true,
        ..CliScript::default()
    });
    let mut live = started(&fake).await;
    let recording = read_recording(&cli).unwrap();
    let pids = [
        recording.pid,
        recording.grandchild_pid.expect("a grandchild"),
    ];
    let platform = hub_platform::native();

    // Closing asks; this CLI does not go.
    live.close().await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    for pid in pids {
        assert!(platform.is_alive(pid), "{pid} ended after close");
    }

    // Killing takes it and its grandchild within 2 seconds.
    let killed = Instant::now();
    live.kill();
    while pids.iter().any(|&pid| platform.is_alive(pid)) {
        assert!(
            killed.elapsed() < Duration::from_secs(2),
            "still alive: {:?}",
            pids.iter()
                .filter(|&&p| platform.is_alive(p))
                .collect::<Vec<_>>()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(matches!(
        live.next_event().await,
        Some(SessionEvent::Exited { .. })
    ));
    assert_eq!(live.next_event().await, None);
}

#[tokio::test]
async fn live_next_event_survives_being_cancelled() {
    let fake = Fake::new();
    let pieces: Vec<String> = (0..200).map(|i| format!("d{i},")).collect();
    let mut lines: Vec<String> = pieces
        .iter()
        .map(|text| {
            json!({"type": "stream_event", "parent_tool_use_id": null, "event": {
                "type": "content_block_delta", "delta": {"type": "text_delta", "text": text}}})
            .to_string()
        })
        .collect();
    lines.push(json!({"type": "result", "subtype": "success", "is_error": false}).to_string());
    claude_on(&fake, vec![("go.".to_string(), lines)]);
    let mut live = started(&fake).await;
    live.prompt(&Prompt::from("go.")).await.unwrap();

    let mut events = Vec::new();
    for _ in 0..20 {
        tokio::select! {
            () = tokio::time::sleep(Duration::from_millis(1)) => {}
            event = live.next_event() => events.push(event.unwrap()),
        }
    }
    loop {
        let event = live.next_event().await.unwrap();
        let end = matches!(event, SessionEvent::TurnEnded(_));
        events.push(event);
        if end {
            break;
        }
    }
    assert_eq!(events.first(), Some(&SessionEvent::TurnStarted {}));
    assert_eq!(events.last(), Some(&SessionEvent::TurnEnded(TurnEnd::Done)));
    let texts: Vec<&str> = events[1..events.len() - 1]
        .iter()
        .map(|e| match e {
            SessionEvent::Text { delta, .. } => delta.as_str(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(texts, pieces);
}

#[tokio::test]
async fn edit_live_has_details() {
    // Handwritten (no real sample): the same `Edit` as the history fixture `edit.jsonl`.
    let fake = Fake::new();
    fake.claude(&[on_prompt(live_lines("turn_edit.jsonl"))]);
    let mut live = started(&fake).await;

    live.prompt(&Prompt::from("Rename a to b in src/main.rs"))
        .await
        .unwrap();
    let events = turn(&mut live).await;
    let live_tools: Vec<Item> = hub_agent_base::session::fold(&events)
        .into_iter()
        .filter(|item| matches!(item, Item::Tool { .. }))
        .collect();
    assert_eq!(live_tools, [edit_item()]);

    let history_tools: Vec<Item> = transcript_items(&fixture("edit.jsonl"))
        .into_iter()
        .filter(|item| matches!(item, Item::Tool { .. }))
        .collect();
    assert_eq!(live_tools, history_tools);
}

#[tokio::test]
async fn live_task_create_reads_tool_use_result() {
    // Handwritten: a `TaskCreate` whose result message has a structured `tool_use_result`;
    // two in one response, whose results come in one message (whose `task` it is cannot be
    // told); one whose `tool_use_result` is a string (as when the call is rejected); a `TaskGet`,
    // whose result has a `task` too but adds nothing.
    let fake = Fake::new();
    let create = |id: &str, subject: &str| {
        json!({"type": "tool_use", "id": id, "name": "TaskCreate",
               "input": {"subject": subject, "description": "d"}})
    };
    let result = |id: &str| json!({"type": "tool_result", "tool_use_id": id, "content": "ok"});
    let assistant = |content: Value| {
        json!({"type": "assistant", "parent_tool_use_id": null,
               "message": {"role": "assistant", "content": content}})
        .to_string()
    };
    let user = |content: Value, structured: Value| {
        json!({"type": "user", "parent_tool_use_id": null,
               "message": {"role": "user", "content": content}, "tool_use_result": structured})
        .to_string()
    };
    let lines = vec![
        assistant(json!([create("toolu_c1", "回答")])),
        user(
            json!([result("toolu_c1")]),
            json!({"task": {"id": "3", "subject": "回答"}}),
        ),
        assistant(json!([create("toolu_c2", "a"), create("toolu_c3", "b")])),
        user(
            json!([result("toolu_c2"), result("toolu_c3")]),
            json!({"task": {"id": "4", "subject": "a"}}),
        ),
        assistant(json!([create("toolu_c4", "x")])),
        user(json!([result("toolu_c4")]), json!("User rejected tool use")),
        assistant(
            json!([{"type": "tool_use", "id": "toolu_g1", "name": "TaskGet",
                          "input": {"taskId": "3"}}]),
        ),
        user(
            json!([result("toolu_g1")]),
            json!({"task": {"id": "3", "subject": "回答", "status": "completed"}}),
        ),
        json!({"type": "result", "subtype": "success", "is_error": false, "result": ""})
            .to_string(),
    ];
    fake.claude(&[on_prompt(lines)]);
    let mut live = started(&fake).await;

    live.prompt(&Prompt::from("go")).await.unwrap();
    let todos: Vec<_> = turn(&mut live)
        .await
        .into_iter()
        .filter_map(|event| match event {
            SessionEvent::ToolCall {
                tool_call_id,
                todos,
                ..
            } => Some(("call", tool_call_id, todos)),
            SessionEvent::ToolResult {
                tool_call_id,
                todos,
                ..
            } => Some(("result", tool_call_id, todos)),
            _ => None,
        })
        .collect();
    let added = ToolTodos {
        op: TodoOp::Add,
        items: vec![TodoEntry {
            id: Some("3".into()),
            text: Some("回答".into()),
            status: Some(TodoStatus::Pending),
        }],
    };
    let none = |kind: &'static str, id: &str| (kind, id.to_string(), None);
    assert_eq!(
        todos,
        [
            none("call", "toolu_c1"),
            ("result", "toolu_c1".to_string(), Some(added)),
            none("call", "toolu_c2"),
            none("call", "toolu_c3"),
            none("result", "toolu_c2"),
            none("result", "toolu_c3"),
            none("call", "toolu_c4"),
            none("result", "toolu_c4"),
            (
                "call",
                "toolu_g1".to_string(),
                Some(ToolTodos {
                    op: TodoOp::Read,
                    items: vec![],
                }),
            ),
            none("result", "toolu_g1"),
        ]
    );
}

/// The events after `Ready` until `Exited`, once the session is closed.
async fn rest_after_close(live: &mut Box<dyn LiveSession>) -> Vec<SessionEvent> {
    live.close().await;
    until_exited(live).await
}

#[tokio::test]
async fn live_start_reports_usage() {
    let fake = Fake::new();
    fake.claude_with(CliScript {
        replies: vec![
            init_rule(&[]),
            usage_rule_with("claude-opus-5-5", 46210, 200000),
        ],
        ..CliScript::default()
    });
    let mut live = fake.start(None).await.unwrap();
    assert_eq!(ready_model(&mut live).await.as_deref(), Some("opus"));
    assert_eq!(
        live.next_event().await,
        Some(SessionEvent::Usage {
            used: 46210,
            size: 200000
        })
    );
    assert_eq!(
        rest_after_close(&mut live).await,
        [SessionEvent::Exited { reason: None }]
    );

    // Going on with a session: `History`, `Ready`, then `Usage`.
    let fake = Fake::new();
    fake.claude_with(CliScript {
        replies: vec![
            init_rule(&[]),
            usage_rule_with("claude-opus-5-5", 46210, 200000),
        ],
        ..CliScript::default()
    });
    let content = fixture_in("compact.jsonl", &fake.work.to_string_lossy(), ID);
    session_file(&fake.account(), &fake.work, ID, &content);
    let mut live = fake.start(Some(ID)).await.unwrap();
    assert!(matches!(
        live.next_event().await,
        Some(SessionEvent::History { .. })
    ));
    assert!(matches!(
        live.next_event().await,
        Some(SessionEvent::Ready { .. })
    ));
    assert_eq!(
        live.next_event().await,
        Some(SessionEvent::Usage {
            used: 46210,
            size: 200000
        })
    );
    rest_after_close(&mut live).await;

    // Nothing used yet is 0, sent as it is.
    let fake = Fake::new();
    fake.claude_with(CliScript {
        replies: vec![
            init_rule(&[]),
            usage_rule_with("claude-opus-5-5", 0, 200000),
        ],
        ..CliScript::default()
    });
    let mut live = started(&fake).await;
    assert_eq!(
        live.next_event().await,
        Some(SessionEvent::Usage {
            used: 0,
            size: 200000
        })
    );
    rest_after_close(&mut live).await;
}

#[tokio::test]
async fn live_start_without_usage() {
    let model = "claude-opus-5-5";
    let answers = [
        json!({"model": model}),
        json!({"model": model, "rawMaxTokens": 200000}),
        json!({"model": model, "totalTokens": 5}),
        json!({"model": model, "totalTokens": 0, "maxTokens": 200000}),
        json!({"model": model, "totalTokens": -1, "rawMaxTokens": 200000}),
        json!({"model": model, "totalTokens": 1.5, "rawMaxTokens": 200000}),
        json!({"model": model, "totalTokens": "5", "rawMaxTokens": 200000}),
        json!({"model": model, "totalTokens": null, "rawMaxTokens": 200000}),
        json!({"model": model, "totalTokens": 5, "rawMaxTokens": -1}),
        json!({"model": model, "totalTokens": 5, "rawMaxTokens": 1.5}),
        json!({"model": model, "totalTokens": 5, "rawMaxTokens": "200000"}),
        json!({"model": model, "totalTokens": 5, "rawMaxTokens": null}),
        json!({"model": model, "totalTokens": 5, "rawMaxTokens": 0}),
    ];
    for answer in answers {
        let fake = Fake::new();
        fake.claude_with(CliScript {
            replies: vec![init_rule(&[]), usage_answer_rule(answer.clone())],
            ..CliScript::default()
        });
        let mut live = fake.start(None).await.unwrap();
        // The model is read as before.
        assert_eq!(
            ready_model(&mut live).await.as_deref(),
            Some("opus"),
            "{answer}"
        );
        assert_eq!(
            rest_after_close(&mut live).await,
            [SessionEvent::Exited { reason: None }],
            "{answer}"
        );
    }

    // An error answer, and no answer at all.
    let error = json!({"type": "control_response", "response": {
        "subtype": "error", "request_id": "__REQUEST__", "error": "Unknown subtype"}});
    for out in [vec![templated(&error)], vec![]] {
        let fake = Fake::new();
        fake.claude_with(CliScript {
            replies: vec![init_rule(&[]), ("\"get_context_usage\"".to_string(), out)],
            ..CliScript::default()
        });
        let mut live = fake.start(None).await.unwrap();
        assert_eq!(ready_model(&mut live).await, None);
        assert_eq!(
            rest_after_close(&mut live).await,
            [SessionEvent::Exited { reason: None }]
        );
    }
}

#[tokio::test]
async fn live_turn_end_reports_usage() {
    let fake = Fake::new();
    let lines = live_lines("turn_thinking.jsonl");
    fake.claude(&[on_prompt(lines.clone())]);
    let mut live = started(&fake).await;

    live.prompt(&Prompt::from("Think carefully")).await.unwrap();
    let events = turn(&mut live).await;

    // What the fixture holds: the model `init` names, and the `result`'s usage of it.
    let parsed: Vec<Value> = lines
        .iter()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let model = parsed
        .iter()
        .find(|l| l["type"] == "system" && l["subtype"] == "init")
        .unwrap()["model"]
        .as_str()
        .unwrap();
    let result = parsed.iter().find(|l| l["type"] == "result").unwrap();
    let last = result["usage"]["iterations"]
        .as_array()
        .unwrap()
        .last()
        .unwrap();
    let used: u64 = [
        "input_tokens",
        "cache_creation_input_tokens",
        "cache_read_input_tokens",
        "output_tokens",
    ]
    .iter()
    .map(|k| last[*k].as_u64().unwrap())
    .sum();
    let size = result["modelUsage"][model]["contextWindow"]
        .as_u64()
        .expect("the fixture's model is in its modelUsage");

    let n = events.len();
    assert_eq!(events[n - 1], SessionEvent::TurnEnded(TurnEnd::Done));
    assert_eq!(events[n - 2], SessionEvent::Usage { used, size });
    let usages = events
        .iter()
        .filter(|e| matches!(e, SessionEvent::Usage { .. }))
        .count();
    assert_eq!(usages, 1, "{events:?}");
}

/// A `system` `init` line naming `model`.
fn init_line(model: &str) -> String {
    json!({"type": "system", "subtype": "init", "model": model}).to_string()
}

/// A `result` line with `usage` and `model_usage` as given.
fn result_line(usage: Value, model_usage: Value) -> String {
    json!({"type": "result", "subtype": "success", "is_error": false, "result": "",
           "usage": usage, "modelUsage": model_usage})
    .to_string()
}

/// `usage` whose one iteration has the four counts given.
fn iteration(input: Value, creation: Value, read: Value, output: Value) -> Value {
    json!({"input_tokens": 9, "iterations": [{"input_tokens": input,
        "cache_creation_input_tokens": creation, "cache_read_input_tokens": read,
        "output_tokens": output}]})
}

/// `modelUsage` holding a background model and `claude-opus-5-5` with `window`.
fn model_usage(window: Value) -> Value {
    json!({"claude-haiku-5-5": {"contextWindow": 1000000},
           "claude-opus-5-5": {"contextWindow": window}})
}

#[tokio::test]
async fn live_turn_end_usage_uses_the_current_model() {
    let usage = iteration(json!(2), json!(49342), json!(0), json!(4));
    let result = result_line(usage, model_usage(json!(200000)));

    let fake = Fake::new();
    fake.claude(&[on_prompt(vec![
        init_line("claude-opus-5-5"),
        result.clone(),
    ])]);
    let mut live = started(&fake).await;
    live.prompt(&Prompt::from("go")).await.unwrap();
    assert_eq!(
        turn(&mut live).await,
        [
            SessionEvent::TurnStarted {},
            SessionEvent::Usage {
                used: 49348,
                size: 200000
            },
            SessionEvent::TurnEnded(TurnEnd::Done)
        ]
    );

    // A model `modelUsage` does not hold: no usage.
    let fake = Fake::new();
    fake.claude(&[on_prompt(vec![init_line("claude-sonnet-5-5"), result])]);
    let mut live = started(&fake).await;
    live.prompt(&Prompt::from("go")).await.unwrap();
    let events = turn(&mut live).await;
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, SessionEvent::Usage { .. })),
        "{events:?}"
    );
    assert_eq!(events.last(), Some(&SessionEvent::TurnEnded(TurnEnd::Done)));
}

#[tokio::test]
async fn live_turn_end_without_usage() {
    let n = || json!(1);
    let window = || model_usage(json!(200000));
    let mut results = vec![
        result_line(json!({"iterations": []}), window()),
        result_line(json!({"input_tokens": 1}), window()),
        json!({"type": "result", "subtype": "success", "is_error": false, "result": "",
               "modelUsage": window()})
        .to_string(),
        json!({"type": "result", "subtype": "success", "is_error": false, "result": "",
               "usage": iteration(n(), n(), n(), n())})
        .to_string(),
        result_line(iteration(n(), n(), n(), n()), model_usage(json!(0))),
        result_line(
            iteration(n(), n(), n(), n()),
            json!({"claude-opus-5-5": {"costUSD": 0}}),
        ),
        result_line(iteration(json!(u64::MAX), n(), n(), n()), window()),
    ];
    // Each of the four counts missing, negative, fractional, a string or `null`.
    for slot in 0..4 {
        for bad in [Value::Null, json!(-1), json!(1.5), json!("1")] {
            let mut counts = [n(), n(), n(), n()];
            counts[slot] = bad.clone();
            let [a, b, c, d] = counts;
            let mut usage = iteration(a, b, c, d);
            if bad.is_null() {
                let key = [
                    "input_tokens",
                    "cache_creation_input_tokens",
                    "cache_read_input_tokens",
                    "output_tokens",
                ][slot];
                usage["iterations"][0].as_object_mut().unwrap().remove(key);
            }
            results.push(result_line(usage, window()));
        }
    }
    // One turn per case, each prompt matched by its number.
    let rules: Vec<(String, Vec<String>)> = results
        .iter()
        .enumerate()
        .map(|(i, result)| {
            (
                format!("case-{i:02}-"),
                vec![init_line("claude-opus-5-5"), result.clone()],
            )
        })
        .collect();
    let fake = Fake::new();
    claude_on(&fake, rules);
    let mut live = started(&fake).await;
    for (i, result) in results.iter().enumerate() {
        live.prompt(&Prompt::from(format!("case-{i:02}-").as_str()))
            .await
            .unwrap();
        assert_eq!(
            turn(&mut live).await,
            [
                SessionEvent::TurnStarted {},
                SessionEvent::TurnEnded(TurnEnd::Done)
            ],
            "{result}"
        );
    }

    // No `init` yet: no model to read the usage by.
    let fake = Fake::new();
    let usage = iteration(n(), n(), n(), n());
    fake.claude(&[on_prompt(vec![result_line(usage, window())])]);
    let mut live = started(&fake).await;
    live.prompt(&Prompt::from("go")).await.unwrap();
    assert_eq!(
        turn(&mut live).await,
        [
            SessionEvent::TurnStarted {},
            SessionEvent::TurnEnded(TurnEnd::Done)
        ]
    );
}

#[tokio::test]
async fn live_model_switch_keeps_usage() {
    let fake = Fake::new();
    let ok = json!({"type": "control_response", "response": {
        "subtype": "success", "request_id": "__REQUEST__", "response": {}}});
    fake.claude_with(CliScript {
        replies: vec![
            init_rule(&[]),
            usage_rule_with("claude-opus-5-5", 46210, 200000),
            ("\"sonnet\"".to_string(), vec![templated(&ok)]),
        ],
        ..CliScript::default()
    });
    let mut live = started(&fake).await;
    assert_eq!(
        live.next_event().await,
        Some(SessionEvent::Usage {
            used: 46210,
            size: 200000
        })
    );
    let mut reply = live.set_model("sonnet").await.unwrap();
    assert_eq!(
        live.next_event().await,
        Some(SessionEvent::ModelChanged {
            model: "sonnet".to_string()
        })
    );
    // The efforts, not known and then known; no `Usage`.
    for effort in [None, Some("high")] {
        let changed = effort_changed(&ALL_EFFORTS, effort);
        assert_eq!(live.next_event().await, Some(changed));
    }
    assert_eq!(reply.try_recv(), Ok(Ok(())));
    assert_eq!(
        rest_after_close(&mut live).await,
        [SessionEvent::Exited { reason: None }]
    );
}

/// What Claude Code 2.1.345 printed for `claude -p` (PRD-17 recording).
const RATE_LIMIT_LINE: &str = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning","resetsAt":1797109200,"rateLimitType":"seven_day","utilization":0.86,"overageStatus":"allowed","overageResetsAt":1798761600,"isUsingOverage":false,"surpassedThreshold":0.75,"unifiedWindows":{"five_hour":{"utilization":0.15,"resetsAt":1796979600,"status":"allowed"},"seven_day":{"utilization":0.86,"resetsAt":1797109200,"status":"allowed_warning","surpassedThreshold":0.75}},"overageEnabled":true},"uuid":"a69deca2-d575-4154-ba48-2d760ac60833","session_id":"c3339f91-d4a3-42d5-9c2e-d419e5ffc7fe","written_at":"2026-12-11T04:56:07.158Z"}"#;

fn window(id: &str, used_bp: u64, resets_at: Option<i64>) -> hub_agent_base::quota::QuotaWindow {
    hub_agent_base::quota::QuotaWindow {
        id: id.to_string(),
        label: id.to_string(),
        used_bp,
        resets_at,
    }
}

/// `quota_of_rate_limit` of a line whose `rate_limit_info` is `info`.
fn quota_of_info(info: Value) -> Option<Vec<hub_agent_base::quota::QuotaWindow>> {
    super::stream::quota_of_rate_limit(
        &json!({"type": "rate_limit_event", "rate_limit_info": info}),
    )
}

/// A `rate_limit_info` with only the top-level window, `utilization` 0.42.
fn top_level(kind: &str) -> Value {
    json!({"rateLimitType": kind, "utilization": 0.42, "resetsAt": 1796979600})
}

#[test]
fn rate_limit_event_maps_to_windows() {
    use super::stream::quota_of_rate_limit;
    let line: Value = serde_json::from_str(RATE_LIMIT_LINE).unwrap();
    let both = Some(vec![
        window("5h", 1500, Some(1796979600)),
        window("7d", 8600, Some(1797109200)),
    ]);
    // V5: both windows of `unifiedWindows`, 5h first.
    assert_eq!(quota_of_rate_limit(&line), both);

    // V9: `status`, `uuid` and `session_id` are not needed.
    let mut bare = line.clone();
    bare["rate_limit_info"]
        .as_object_mut()
        .unwrap()
        .remove("status");
    bare.as_object_mut().unwrap().remove("uuid");
    bare.as_object_mut().unwrap().remove("session_id");
    assert_eq!(quota_of_rate_limit(&bare), both);

    // V6: one window, from the top level, when there is no `unifiedWindows`.
    assert_eq!(
        quota_of_info(top_level("five_hour")),
        Some(vec![window("5h", 4200, Some(1796979600))])
    );
    assert_eq!(
        quota_of_info(top_level("seven_day")),
        Some(vec![window("7d", 4200, Some(1796979600))])
    );
    let mut no_reset = top_level("five_hour");
    no_reset.as_object_mut().unwrap().remove("resetsAt");
    assert_eq!(
        quota_of_info(no_reset),
        Some(vec![window("5h", 4200, None)])
    );
    let mut null_reset = top_level("five_hour");
    null_reset["resetsAt"] = Value::Null;
    assert_eq!(
        quota_of_info(null_reset),
        Some(vec![window("5h", 4200, None)])
    );

    // V7: `unifiedWindows` without either name falls back to the top level; with one name it
    // is that one alone.
    for unified in [
        json!({}),
        json!({"overage": {"utilization": 0.5, "resetsAt": 1}}),
    ] {
        let mut info = top_level("seven_day");
        info["unifiedWindows"] = unified;
        assert_eq!(
            quota_of_info(info),
            Some(vec![window("7d", 4200, Some(1796979600))])
        );
    }
    let mut info = top_level("seven_day");
    info["unifiedWindows"] = json!({"five_hour": {"utilization": 0.24, "resetsAt": 1796979600}});
    assert_eq!(
        quota_of_info(info),
        Some(vec![window("5h", 2400, Some(1796979600))])
    );

    // V8: other names in `unifiedWindows` are dropped; another top-level type is no window.
    let mut info = line["rate_limit_info"].clone();
    info["unifiedWindows"]["overage"] = json!({"utilization": 0.5, "resetsAt": 1});
    info["unifiedWindows"]["seven_day_opus"] = json!({"utilization": 0.7});
    assert_eq!(quota_of_info(info), both);
    for kind in ["overage", "seven_day_opus", "seven_day_sonnet"] {
        assert_eq!(quota_of_info(top_level(kind)), None, "{kind}");
    }

    // V9: `rate_limit_info` missing or not an object.
    assert_eq!(
        quota_of_rate_limit(&json!({"type": "rate_limit_event"})),
        None
    );
    for info in [json!("x"), json!([1]), Value::Null] {
        assert_eq!(quota_of_info(info.clone()), None, "{info}");
    }
    // V9: a `utilization` used that is not a finite, non-negative number.
    for utilization in [json!("0.5"), Value::Null, json!(-0.1)] {
        let mut info = top_level("five_hour");
        info["utilization"] = utilization.clone();
        assert_eq!(quota_of_info(info), None, "{utilization}");
        let mut info = line["rate_limit_info"].clone();
        info["unifiedWindows"]["seven_day"]["utilization"] = utilization.clone();
        assert_eq!(quota_of_info(info), None, "{utilization}");
    }
    let mut info = top_level("five_hour");
    info.as_object_mut().unwrap().remove("utilization");
    assert_eq!(quota_of_info(info), None);
    // V9: a `resetsAt` used that is set but not an integer.
    for resets_at in [json!("x"), json!(1.5)] {
        let mut info = top_level("five_hour");
        info["resetsAt"] = resets_at.clone();
        assert_eq!(quota_of_info(info), None, "{resets_at}");
        let mut info = line["rate_limit_info"].clone();
        info["unifiedWindows"]["five_hour"]["resetsAt"] = resets_at.clone();
        assert_eq!(quota_of_info(info), None, "{resets_at}");
    }

    // V10: rounded to the nearest basis point; more than 100 % is kept.
    for (utilization, used_bp) in [
        (json!(0.86), 8600),
        (json!(0.87), 8700),
        (json!(0.24), 2400),
        (json!(0.123456), 1235),
        (json!(0.00004), 0),
        (json!(0.00006), 1),
        (json!(1.25), 12500),
        (json!(0), 0),
    ] {
        let mut info = top_level("five_hour");
        info["utilization"] = utilization.clone();
        assert_eq!(
            quota_of_info(info),
            Some(vec![window("5h", used_bp, Some(1796979600))]),
            "{utilization}"
        );
    }
}

#[test]
fn rate_limit_event_tells_the_extra_usage() {
    let line: Value = serde_json::from_str(RATE_LIMIT_LINE).unwrap();
    let extra = |change: Value| {
        let mut line = line.clone();
        let info = line["rate_limit_info"].as_object_mut().unwrap();
        for (key, value) in change.as_object().unwrap() {
            info.insert(key.clone(), value.clone());
        }
        let windows = super::stream::quota_of_rate_limit(&line).unwrap_or_default();
        super::stream::extra_of_rate_limit(&line, &windows).map(|e| (e.available, e.spending_until))
    };
    assert_eq!(extra(json!({})), Some((true, None)));
    assert_eq!(extra(json!({"overageEnabled": false})), Some((false, None)));
    assert_eq!(
        extra(json!({"overageStatus": "rejected"})),
        Some((false, None))
    );
    // Used: until the full windows have reset.
    let full = json!({"five_hour": {"utilization": 1.0, "resetsAt": 1796979600},
                      "seven_day": {"utilization": 0.5, "resetsAt": 1797109200}});
    assert_eq!(
        extra(json!({"isUsingOverage": true, "unifiedWindows": full})),
        Some((true, Some(1796979600)))
    );
    // None full: a model's own limit, whose reset is the top level's.
    let model = json!({"isUsingOverage": true, "rateLimitType": "seven_day_opus",
                       "resetsAt": 1797000000});
    assert_eq!(extra(model), Some((true, Some(1797000000))));
    // The extra usage's own reset is not the plan's.
    let own = json!({"isUsingOverage": true, "rateLimitType": "overage",
                     "resetsAt": 1798761600});
    assert_eq!(extra(own), Some((true, Some(1796979600))));

    let bare = json!({"type": "rate_limit_event",
                      "rate_limit_info": top_level("five_hour")});
    assert_eq!(super::stream::extra_of_rate_limit(&bare, &[]), None);
    // Not used now: that does not tell whether there is any.
    let mut unused = bare.clone();
    unused["rate_limit_info"]["isUsingOverage"] = json!(false);
    assert_eq!(super::stream::extra_of_rate_limit(&unused, &[]), None);
}

/// A turn recorded from Claude Code 2.1.345 (`turn_rate_limit.jsonl`, trimmed): its
/// `rate_limit_event` is one `Quota` before the turn ends.
#[tokio::test]
async fn live_turn_reports_quota() {
    let fake = Fake::new();
    fake.claude(&[on_prompt(live_lines("turn_rate_limit.jsonl"))]);
    let mut live = started(&fake).await;

    live.prompt(&Prompt::from("Say ok")).await.unwrap();
    let events = turn(&mut live).await;

    let quotas: Vec<usize> = events
        .iter()
        .enumerate()
        .filter(|(_, e)| matches!(e, SessionEvent::Quota { .. }))
        .map(|(i, _)| i)
        .collect();
    assert_eq!(quotas.len(), 1, "{events:?}");
    let at = quotas[0];
    assert_eq!(
        events[at],
        SessionEvent::Quota {
            windows: vec![
                window("5h", 2400, Some(1796979600)),
                window("7d", 8700, Some(1797109200)),
            ],
            extra: Some(hub_agent_base::quota::ExtraUsage {
                available: true,
                spending_until: None,
            }),
        }
    );
    assert_eq!(events.last(), Some(&SessionEvent::TurnEnded(TurnEnd::Done)));
    let between = &events[at + 1..events.len() - 1];
    assert!(
        between
            .iter()
            .all(|e| matches!(e, SessionEvent::Usage { .. })),
        "{events:?}"
    );
}

/// Events until (and with) the `n`-th `TurnEnded`.
async fn turns(live: &mut Box<dyn LiveSession>, n: usize) -> Vec<SessionEvent> {
    let mut events = Vec::new();
    for _ in 0..n {
        events.extend(turn(live).await);
    }
    events
}

/// One item of a `Background` list as compared: its start is `None` when it lies in
/// `now` (a start the Hub took as the time it read the task), as a schedule's is.
type Work = (String, BackgroundKind, Option<i64>);

/// The `Background` lists among `events`, read between `now.start` and `now.end` (Unix
/// milliseconds).
fn backgrounds(events: &[SessionEvent], now: std::ops::RangeInclusive<i64>) -> Vec<Vec<Work>> {
    events
        .iter()
        .filter_map(|e| match e {
            SessionEvent::Background { items } => Some(work_of(items, &now)),
            _ => None,
        })
        .collect()
}

fn work_of(items: &[BackgroundItem], now: &std::ops::RangeInclusive<i64>) -> Vec<Work> {
    items
        .iter()
        .map(|i| {
            let started = i.started_at.filter(|at| !now.contains(at));
            (i.id.clone(), i.kind, started)
        })
        .collect()
}

/// `(id, kind, start)` written short.
fn w(id: &str, kind: BackgroundKind, started_at: Option<i64>) -> Work {
    (id.to_string(), kind, started_at)
}

/// The descriptions of the work in `events`, by id (the last one given).
fn descriptions(events: &[SessionEvent]) -> HashMap<String, String> {
    events
        .iter()
        .filter_map(|e| match e {
            SessionEvent::Background { items } => Some(items),
            _ => None,
        })
        .flatten()
        .map(|i| (i.id.clone(), i.description.clone()))
        .collect()
}

/// The index of the first `TurnEnded` in `events`.
fn first_end(events: &[SessionEvent]) -> usize {
    events
        .iter()
        .position(|e| matches!(e, SessionEvent::TurnEnded(_)))
        .unwrap()
}

/// The fixture's lines printed on the prompt `go.`, read up to its `n`-th `TurnEnded`; with
/// the time the reading took, in Unix milliseconds.
async fn printed(name: &str, n: usize) -> (Vec<SessionEvent>, std::ops::RangeInclusive<i64>) {
    let fake = Fake::new();
    claude_on(&fake, vec![("go.".to_string(), live_lines(name))]);
    let mut live = started(&fake).await;
    let from = super::background::now_ms();
    live.prompt(&Prompt::from("go.")).await.unwrap();
    let events = turns(&mut live, n).await;
    (events, from..=super::background::now_ms())
}

#[tokio::test]
async fn live_background_shell_and_subagent() {
    use BackgroundKind::{Shell, Subagent};
    let (events, now) = printed("background_subagent.jsonl", 4).await;
    let shell = w("br20o1b8d", Shell, Some(1796973435030));
    let agent = w("a5200ea2cec6ebb4c", Subagent, Some(1796973435260));
    let child = w("b29xzjwdi", Shell, Some(1796973437268));
    assert_eq!(
        backgrounds(&events, now.clone()),
        [
            vec![shell.clone()],
            vec![shell.clone(), agent.clone()],
            vec![shell.clone(), agent.clone(), child.clone()],
            vec![agent.clone(), child.clone()],
            vec![agent.clone()],
            vec![],
        ]
    );
    let end = first_end(&events);
    assert_eq!(backgrounds(&events[..end], now.clone()).len(), 2);
    let descriptions = descriptions(&events);
    assert_eq!(descriptions["br20o1b8d"], "Wait 30 seconds then print done");
    assert_eq!(descriptions["a5200ea2cec6ebb4c"], "wait");
    assert_eq!(descriptions["b29xzjwdi"], "Wait 60 seconds");
}

#[tokio::test]
async fn live_monitor_and_foreground_subagents() {
    use BackgroundKind::{Monitor, Shell, Subagent};
    let (events, now) = printed("foreground_subagents.jsonl", 2).await;
    let monitor = w("b768tmtyv", Monitor, Some(1796973983338));
    let a = w("a6bcaf5654a5aeba3", Subagent, None);
    let b = w("a9d2b3de572d56251", Subagent, None);
    assert_eq!(
        backgrounds(&events, now.clone()),
        [
            vec![w("b768tmtyv", Shell, Some(1796973983338))],
            vec![monitor.clone()],
            vec![monitor.clone(), a.clone()],
            vec![monitor.clone(), a.clone(), b.clone()],
            vec![monitor.clone(), b.clone()],
            vec![monitor.clone()],
            vec![],
        ]
    );
    // The foreground sub-agents' starts are when they were read.
    let starts: Vec<Option<i64>> = events
        .iter()
        .filter_map(|e| match e {
            SessionEvent::Background { items } => Some(items),
            _ => None,
        })
        .flatten()
        .filter(|i| i.kind == Subagent)
        .map(|i| i.started_at)
        .collect();
    assert!(!starts.is_empty());
    assert!(
        starts
            .iter()
            .all(|at| at.is_some_and(|at| now.contains(&at))),
        "{starts:?}"
    );
    let end = first_end(&events);
    assert_eq!(
        backgrounds(&events[end..], now.clone()),
        [Vec::<Work>::new()]
    );
    let descriptions = descriptions(&events);
    assert_eq!(descriptions["b768tmtyv"], "probe");
    assert_eq!(descriptions["a6bcaf5654a5aeba3"], "a");
    assert_eq!(descriptions["a9d2b3de572d56251"], "b");
}

#[tokio::test]
async fn live_foreground_bash_is_not_background() {
    use BackgroundKind::{Shell, Subagent};
    let (events, now) = printed("foreground_bash.jsonl", 3).await;
    let shell = w("bcc9g0xog", Shell, Some(1796974757482));
    let agent = w("a68ab8caa4b616f64", Subagent, Some(1796974758186));
    let lists = backgrounds(&events, now);
    assert!(lists.iter().flatten().all(|(id, _, _)| id != "bly62d6wf"));
    assert_eq!(
        lists,
        [
            vec![shell.clone()],
            vec![shell.clone(), agent],
            vec![shell],
            vec![],
        ]
    );
}

#[tokio::test]
async fn live_stop_hook_crons() {
    use BackgroundKind::{Scheduled, Shell};
    let fake = Fake::new();
    let cli = claude_on(
        &fake,
        vec![("go.".to_string(), live_lines("stop_hook_crons.jsonl"))],
    );
    let mut live = started(&fake).await;
    let from = super::background::now_ms();
    live.prompt(&Prompt::from("go.")).await.unwrap();
    let events = turns(&mut live, 3).await;
    let now = from..=super::background::now_ms();
    let shell = w("bsf3vgrfm", Shell, Some(1796973846729));
    let woke = w("7b971670", Scheduled, None);
    let tick = w("f4a4a5e8", Scheduled, None);
    assert_eq!(
        backgrounds(&events, now),
        [
            vec![shell.clone()],
            vec![shell.clone(), woke.clone(), tick],
            vec![shell, woke.clone()],
            vec![woke],
        ]
    );
    let descriptions = descriptions(&events);
    assert_eq!(descriptions["7b971670"], "reply woke");
    assert_eq!(descriptions["f4a4a5e8"], "reply tick");
    // The shell can be stopped, a schedule cannot (PRD-20 ADR-20-1).
    for item in events.iter().flat_map(|e| match e {
        SessionEvent::Background { items } => items.as_slice(),
        _ => &[],
    }) {
        assert_eq!(item.stoppable, item.kind == Shell, "{item:?}");
    }
    for id in [
        "60355cc5-e3fc-434b-926f-96b62c25a8cd",
        "0133e097-a301-462a-a428-db64a74829dc",
        "d853bc90-65ed-4ccf-a814-f7bff28b291b",
    ] {
        assert_eq!(
            response_to(&cli, id).await,
            json!({"subtype": "success", "request_id": id, "response": {}})
        );
    }
}

/// The two prompts of the race recording: `go.` (its first part), then, once that turn has
/// ended, `raced.` (the rest). Returns the events after `raced.`, up to the wake-up turn's
/// end, and the time they were read in.
async fn race() -> (
    Vec<SessionEvent>,
    Vec<SessionEvent>,
    std::ops::RangeInclusive<i64>,
) {
    let fake = Fake::new();
    claude_on(
        &fake,
        vec![
            ("raced.".to_string(), live_lines("race_second.jsonl")),
            ("go.".to_string(), live_lines("race_first.jsonl")),
        ],
    );
    let mut live = started(&fake).await;
    let from = super::background::now_ms();
    live.prompt(&Prompt::from("go.")).await.unwrap();
    let first = turn(&mut live).await;
    live.prompt(&Prompt::from("raced.")).await.unwrap();
    let second = turns(&mut live, 3).await;
    (first, second, from..=super::background::now_ms())
}

#[tokio::test]
async fn live_one_shot_wakeup_leaves() {
    use BackgroundKind::{Scheduled, Shell};
    let (first, second, now) = race().await;
    let shell = w("b2t52zf74", Shell, Some(1796974758412));
    let wakeup = w("5ae143a7", Scheduled, None);
    let mut lists = backgrounds(&first, now.clone());
    lists.extend(backgrounds(&second, now));
    assert_eq!(
        lists,
        [
            vec![shell.clone()],
            vec![shell, wakeup.clone()],
            vec![wakeup],
            vec![],
        ]
    );
    // The last one in the wake-up turn, before its end, from its Stop hook.
    let ends: Vec<usize> = second
        .iter()
        .enumerate()
        .filter(|(_, e)| matches!(e, SessionEvent::TurnEnded(_)))
        .map(|(i, _)| i)
        .collect();
    let last = second
        .iter()
        .rposition(|e| matches!(e, SessionEvent::Background { .. }))
        .unwrap();
    assert!(ends[1] < last && last < ends[2], "{second:?}");
}

#[tokio::test]
async fn live_background_not_sent_when_unchanged() {
    let fake = Fake::new();
    claude_on(
        &fake,
        vec![("go.".to_string(), live_lines("turn_tool.jsonl"))],
    );
    let mut live = started(&fake).await;
    no_event(&mut live).await;
    live.prompt(&Prompt::from("go.")).await.unwrap();
    let events = turn(&mut live).await;
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, SessionEvent::Background { .. })),
        "{events:?}"
    );
}

/// `n` turns done: `TurnStarted`, `TurnEnded(Done)`, `n` times.
fn done_turns(n: usize) -> Vec<SessionEvent> {
    (0..n)
        .flat_map(|_| {
            [
                SessionEvent::TurnStarted {},
                SessionEvent::TurnEnded(TurnEnd::Done),
            ]
        })
        .collect()
}

/// The `TurnStarted` and `TurnEnded` among `events`, in order.
fn turn_marks(events: &[SessionEvent]) -> Vec<SessionEvent> {
    events
        .iter()
        .filter(|e| matches!(e, SessionEvent::TurnStarted {} | SessionEvent::TurnEnded(_)))
        .cloned()
        .collect()
}

#[tokio::test]
async fn live_own_turns_start() {
    let fake = Fake::new();
    claude_on(
        &fake,
        vec![("go.".to_string(), live_lines("background_subagent.jsonl"))],
    );
    let mut live = started(&fake).await;
    // Started, no prompt yet: no turn.
    no_event(&mut live).await;
    live.prompt(&Prompt::from("go.")).await.unwrap();
    let events = turns(&mut live, 4).await;
    // The prompt's turn, then the three the CLI started by itself (their `init`s).
    assert_eq!(turn_marks(&events), done_turns(4));
    no_event(&mut live).await;
}

#[tokio::test]
async fn live_own_turn_can_be_interrupted() {
    let fake = Fake::new();
    claude_on(
        &fake,
        vec![
            (
                "go.".to_string(),
                live_lines("interrupt_own_turn_before.jsonl"),
            ),
            (
                ON_INTERRUPT.to_string(),
                answering(&live_lines("interrupt_own_turn_after.jsonl"), "int_1"),
            ),
        ],
    );
    let mut live = started(&fake).await;
    live.prompt(&Prompt::from("go.")).await.unwrap();
    // Up to the second `TurnStarted`: the turn the CLI started by itself.
    let mut before = Vec::new();
    while before
        .iter()
        .filter(|e| matches!(e, SessionEvent::TurnStarted {}))
        .count()
        < 2
    {
        before.push(live.next_event().await.expect("an event"));
    }
    let last_list = before
        .iter()
        .rev()
        .find_map(|e| match e {
            SessionEvent::Background { items } => Some(items.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        last_list.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
        ["bjr69hlxz"]
    );

    let mut reply = live.interrupt().await.unwrap();
    let own = turn(&mut live).await;
    assert_eq!(
        own.last(),
        Some(&SessionEvent::TurnEnded(TurnEnd::Interrupted))
    );
    assert!(
        !own.iter()
            .any(|e| matches!(e, SessionEvent::Background { .. })),
        "{own:?}"
    );
    assert_eq!(reply.try_recv(), Ok(Ok(())));

    // The background shell goes on, ends and wakes the CLI for another turn.
    let after = turn(&mut live).await;
    let marks: Vec<&SessionEvent> = after
        .iter()
        .filter(|e| {
            matches!(
                e,
                SessionEvent::TurnStarted {}
                    | SessionEvent::TurnEnded(_)
                    | SessionEvent::Background { .. }
            )
        })
        .collect();
    assert_eq!(
        marks,
        [
            &SessionEvent::Background { items: vec![] },
            &SessionEvent::TurnStarted {},
            &SessionEvent::TurnEnded(TurnEnd::Done)
        ]
    );
}

#[tokio::test]
async fn live_prompt_racing_an_own_turn() {
    let (_, second, _) = race().await;
    // `raced.`'s `TurnStarted` stands for the turn the CLI started by itself (its `init` is
    // not one more); its `result` ends it, and the `init` right after starts the Hub's turn.
    // Then the wake-up turn.
    assert_eq!(turn_marks(&second), done_turns(3));
}

const ON_STOP: &str = "\"subtype\":\"stop_task\"";

/// A rule printing `lines` when the fake reads the `stop_task` of `task_id`.
fn on_stop(task_id: &str, lines: Vec<String>) -> (String, Vec<String>) {
    (format!("\"task_id\":\"{task_id}\""), lines)
}

/// Asserts every item of every `Background` among `events` can be stopped.
fn assert_all_stoppable(events: &[SessionEvent]) {
    for event in events {
        if let SessionEvent::Background { items } = event {
            assert!(items.iter().all(|i| i.stoppable), "{items:?}");
        }
    }
}

/// Events up to and with the next `Background` (more if none comes: the test then fails).
async fn until_background(live: &mut Box<dyn LiveSession>) -> Vec<SessionEvent> {
    let mut events = Vec::new();
    loop {
        let event = live.next_event().await.expect("an event");
        let end = matches!(event, SessionEvent::Background { .. });
        events.push(event);
        if end {
            return events;
        }
    }
}

/// Events up to and with the first one `last` accepts.
async fn until_event(
    live: &mut Box<dyn LiveSession>,
    last: impl Fn(&SessionEvent) -> bool,
) -> Vec<SessionEvent> {
    let mut events = Vec::new();
    loop {
        let event = live.next_event().await.expect("an event");
        let end = last(&event);
        events.push(event);
        if end {
            return events;
        }
    }
}

#[tokio::test]
async fn live_stop_task_stops_background_work() {
    // `bgstop`: a background shell, a background sub-agent (with its own shell and monitor)
    // and a monitor, stopped one by one (Claude Code 2.1.345).
    use BackgroundKind::{Monitor, Shell, Subagent};
    let fake = Fake::new();
    let cli = claude_on(
        &fake,
        vec![
            ("go.".to_string(), live_lines("stop_background.jsonl")),
            on_stop(
                "b1pk0n6hl",
                answering(&live_lines("stop_background_shell.jsonl"), "stop_1"),
            ),
            on_stop(
                "af58ef03f751966d9",
                answering(&live_lines("stop_background_subagent.jsonl"), "stop_2"),
            ),
            on_stop(
                "b7mankyh9",
                answering(&live_lines("stop_background_monitor.jsonl"), "stop_3"),
            ),
        ],
    );
    let mut live = started(&fake).await;
    // Every start is the recording's `start_time`: none lies in the test's time.
    let now = 0..=0;
    let b = w("b1pk0n6hl", Shell, Some(1797086470599));
    let a = w("af58ef03f751966d9", Subagent, Some(1797086471200));
    let m = w("b7mankyh9", Monitor, Some(1797086472432));
    let c = w("bl8pbdwk0", Shell, Some(1797086472627));
    let n = w("btz2biejt", Monitor, Some(1797086476595));
    let as_shell = |(id, _, at): &Work| (id.clone(), Shell, *at);

    live.prompt(&Prompt::from("go.")).await.unwrap();
    let mut events = turn(&mut live).await;
    assert_eq!(
        backgrounds(&events, now.clone()),
        [
            vec![b.clone()],
            vec![b.clone(), a.clone()],
            vec![b.clone(), a.clone(), as_shell(&m)],
            vec![b.clone(), a.clone(), m.clone()],
            vec![b.clone(), a.clone(), m.clone(), c.clone()],
        ]
    );
    let after = until_event(&mut live, |e| match e {
        SessionEvent::Background { items } => items
            .iter()
            .any(|i| i.id == "btz2biejt" && i.kind == Monitor),
        _ => false,
    })
    .await;
    assert_eq!(
        backgrounds(&after, now.clone()),
        [
            vec![b.clone(), a.clone(), m.clone(), c.clone(), as_shell(&n)],
            vec![b, a.clone(), m.clone(), c.clone(), n.clone()],
        ]
    );
    events.extend(after);

    // The shell: the request is the SDK's, two fields.
    let mut reply = live.stop_task("b1pk0n6hl").await.unwrap();
    let line = wait_sent(&cli, |l| l["request"]["subtype"] == "stop_task").await;
    assert_eq!(line["type"], "control_request");
    assert_eq!(
        line["request"],
        json!({"subtype": "stop_task", "task_id": "b1pk0n6hl"})
    );
    let id = line["request_id"].as_str().unwrap().to_string();
    assert!(id.starts_with("req_"), "{id}");
    let others: Vec<Value> = sent(&cli)
        .into_iter()
        .filter(|l| l["type"] == "control_request" && l["request"]["subtype"] != "stop_task")
        .map(|l| l["request_id"].clone())
        .collect();
    assert!(!others.is_empty());
    assert!(!others.contains(&json!(id)), "{others:?}");
    let shell = live.next_event().await.unwrap();
    assert_eq!(
        backgrounds(std::slice::from_ref(&shell), now.clone()),
        [vec![a.clone(), m.clone(), c.clone(), n.clone()]]
    );
    events.push(shell);
    no_event(&mut live).await;
    assert_eq!(reply.try_recv(), Ok(Ok(())));

    // The sub-agent: its own shell and monitor end with it; the CLI then starts a turn by
    // itself, which shows the stop left the Hub's turn state alone.
    let mut reply = live.stop_task("af58ef03f751966d9").await.unwrap();
    let agent = until_event(&mut live, |e| *e == SessionEvent::TurnStarted {}).await;
    assert_eq!(
        backgrounds(&agent, now.clone()),
        [
            vec![m.clone(), c, n.clone()],
            vec![m.clone(), n],
            vec![m.clone()],
        ]
    );
    assert_eq!(
        agent
            .iter()
            .filter(|e| !matches!(e, SessionEvent::Background { .. }))
            .collect::<Vec<_>>(),
        [&SessionEvent::TurnStarted {}]
    );
    assert_eq!(reply.try_recv(), Ok(Ok(())));
    events.extend(agent);

    // The monitor: the list is empty before that turn ends.
    let mut reply = live.stop_task("b7mankyh9").await.unwrap();
    let rest = turn(&mut live).await;
    let empty = rest
        .iter()
        .position(|e| *e == SessionEvent::Background { items: vec![] })
        .expect("an empty list");
    assert!(empty < rest.len() - 1);
    assert_eq!(rest.last(), Some(&SessionEvent::TurnEnded(TurnEnd::Done)));
    assert_eq!(reply.try_recv(), Ok(Ok(())));
    events.extend(rest);
    assert_all_stoppable(&events);
}

/// The `Background` lists among `events`, each as its `(id, kind)` sorted by id.
fn sorted_backgrounds(events: &[SessionEvent]) -> Vec<Vec<(String, BackgroundKind)>> {
    events
        .iter()
        .filter_map(|e| match e {
            SessionEvent::Background { items } => {
                let mut list: Vec<_> = items.iter().map(|i| (i.id.clone(), i.kind)).collect();
                list.sort_by(|a, b| a.0.cmp(&b.0));
                Some(list)
            }
            _ => None,
        })
        .collect()
}

/// `(id, kind)` written short.
fn k(id: &str, kind: BackgroundKind) -> (String, BackgroundKind) {
    (id.to_string(), kind)
}

#[tokio::test]
async fn live_stop_task_leaves_the_turn() {
    // `fgstop`: two foreground sub-agents in one turn, each with its own background shell;
    // stopping both lets the turn end as it would (Claude Code 2.1.345).
    use BackgroundKind::{Shell, Subagent};
    let fake = Fake::new();
    claude_on(
        &fake,
        vec![
            ("go.".to_string(), live_lines("stop_foreground.jsonl")),
            on_stop(
                "a20495f7266745d9a",
                answering(&live_lines("stop_foreground_one.jsonl"), "stop_1"),
            ),
            on_stop(
                "a10d0f2d9a16b93d4",
                answering(&live_lines("stop_foreground_two.jsonl"), "stop_2"),
            ),
        ],
    );
    let mut live = started(&fake).await;
    let one = k("a10d0f2d9a16b93d4", Subagent);
    let two = k("a20495f7266745d9a", Subagent);
    let one_shell = k("bckrw1u5t", Shell);
    let two_shell = k("bgkk11zq0", Shell);

    live.prompt(&Prompt::from("go.")).await.unwrap();
    let mut events = until_event(&mut live, |e| match e {
        SessionEvent::Background { items } => items.len() == 4,
        _ => false,
    })
    .await;
    assert_eq!(
        sorted_backgrounds(&events).last().unwrap(),
        &vec![one.clone(), two, one_shell.clone(), two_shell.clone()]
    );
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, SessionEvent::TurnEnded(_))),
        "{events:?}"
    );

    let mut reply = live.stop_task("a20495f7266745d9a").await.unwrap();
    let mut first = until_background(&mut live).await;
    first.extend(until_background(&mut live).await);
    assert_eq!(
        sorted_backgrounds(&first),
        [
            vec![one.clone(), one_shell, two_shell.clone()],
            vec![one, two_shell.clone()],
        ]
    );
    assert_eq!(reply.try_recv(), Ok(Ok(())));
    events.extend(first);

    let mut reply = live.stop_task("a10d0f2d9a16b93d4").await.unwrap();
    let rest = turn(&mut live).await;
    assert_eq!(sorted_backgrounds(&rest), [vec![two_shell], vec![]]);
    assert_eq!(rest.last(), Some(&SessionEvent::TurnEnded(TurnEnd::Done)));
    assert_eq!(reply.try_recv(), Ok(Ok(())));
    events.extend(rest);
    assert_eq!(
        events
            .iter()
            .filter(|e| **e == SessionEvent::TurnStarted {})
            .count(),
        1,
        "{events:?}"
    );
    assert_all_stoppable(&events);
}

#[tokio::test]
async fn live_stop_task_of_a_subagents_shell() {
    // `owned`: a background sub-agent waits for its two shells; one shell is stopped alone,
    // then the sub-agent, and the other shell with it (Claude Code 2.1.345).
    use BackgroundKind::{Shell, Subagent};
    let fake = Fake::new();
    claude_on(
        &fake,
        vec![
            ("go.".to_string(), live_lines("stop_owned.jsonl")),
            on_stop(
                "bhk60hcj3",
                answering(&live_lines("stop_owned_child.jsonl"), "stop_1"),
            ),
            on_stop(
                "a46e2779ccc8bb636",
                answering(&live_lines("stop_owned_agent.jsonl"), "stop_2"),
            ),
        ],
    );
    let mut live = started(&fake).await;
    let now = 0..=0;

    live.prompt(&Prompt::from("go.")).await.unwrap();
    let mut events = turns(&mut live, 2).await;
    let got = backgrounds(&events, now.clone());
    let agent = got[0][0].clone();
    assert_eq!(agent.0, "a46e2779ccc8bb636");
    assert_eq!(agent.1, Subagent);
    let child = got[1][1].clone();
    let other = got[2][2].clone();
    assert_eq!((child.0.as_str(), child.1), ("bhk60hcj3", Shell));
    assert_eq!((other.0.as_str(), other.1), ("bdlsbhbb2", Shell));
    assert_eq!(
        got,
        [
            vec![agent.clone()],
            vec![agent.clone(), child.clone()],
            vec![agent.clone(), child, other.clone()],
        ]
    );

    let mut reply = live.stop_task("bhk60hcj3").await.unwrap();
    let stopped = until_background(&mut live).await;
    assert_eq!(
        backgrounds(&stopped, now.clone()),
        [vec![agent, other.clone()]]
    );
    events.extend(stopped);
    no_event(&mut live).await;
    assert_eq!(reply.try_recv(), Ok(Ok(())));

    let mut reply = live.stop_task("a46e2779ccc8bb636").await.unwrap();
    let rest = turn(&mut live).await;
    // In order: the two lists, then the turn the CLI starts by itself, then its end.
    let marks: Vec<SessionEvent> = rest
        .iter()
        .filter(|e| {
            matches!(
                e,
                SessionEvent::Background { .. }
                    | SessionEvent::TurnStarted {}
                    | SessionEvent::TurnEnded(_)
            )
        })
        .cloned()
        .collect();
    assert_eq!(backgrounds(&marks, now.clone()), [vec![other], vec![]]);
    assert_eq!(
        marks[2..],
        [
            SessionEvent::TurnStarted {},
            SessionEvent::TurnEnded(TurnEnd::Done)
        ]
    );
    assert_eq!(reply.try_recv(), Ok(Ok(())));
    events.extend(rest);
    assert_all_stoppable(&events);
}

#[tokio::test]
async fn live_stop_task_errors() {
    // The CLI refuses: the error's text.
    let fake = Fake::new();
    let refused = json!({"type": "control_response", "response": {
        "subtype": "error", "request_id": "__REQUEST__", "error": "cannot"}});
    claude_on(
        &fake,
        vec![(ON_STOP.to_string(), vec![templated(&refused)])],
    );
    let mut live = started(&fake).await;
    let mut reply = live.stop_task("x").await.unwrap();
    no_event(&mut live).await;
    assert_eq!(
        reply.try_recv(),
        Ok(Err(DriverError::Rejected("cannot".to_string())))
    );

    // The CLI ends first: the sender is dropped; after it, nothing is sent.
    let fake = Fake::new();
    fake.claude(&[]);
    let mut live = started(&fake).await;
    let reply = live.stop_task("x").await.unwrap();
    live.close().await;
    until_exited(&mut live).await;
    assert!(reply.await.is_err());
    assert!(matches!(
        live.stop_task("x").await,
        Err(DriverError::Exited)
    ));
}

/// The events of a compaction's turn as short marks: `TurnStarted`, `CompactStarted`,
/// `CompactEnded`, `Usage`, `TurnEnded`, `ToolCall` and `ToolResult`; the rest left out.
fn compaction_marks(events: &[SessionEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            SessionEvent::TurnStarted {} => Some("turn_started".to_string()),
            SessionEvent::CompactStarted { trigger } => {
                Some(format!("compact_started:{trigger:?}"))
            }
            SessionEvent::CompactEnded { ok } => Some(format!("compact_ended:{ok}")),
            SessionEvent::Usage { .. } => Some("usage".to_string()),
            SessionEvent::TurnEnded(end) => Some(format!("turn_ended:{end:?}")),
            SessionEvent::ToolCall { .. } => Some("tool_call".to_string()),
            SessionEvent::ToolResult { .. } => Some("tool_result".to_string()),
            _ => None,
        })
        .collect()
}

/// `/compact`, with `instruction` when given.
fn compact(instruction: Option<&str>) -> HubCommand {
    HubCommand::Compact {
        instruction: instruction.map(str::to_string),
    }
}

/// The subtypes of the control requests the Hub wrote, in order.
fn control_subtypes(cli: &Path) -> Vec<String> {
    sent(cli)
        .into_iter()
        .filter(|l| l["type"] == "control_request")
        .map(|l| {
            l["request"]["subtype"]
                .as_str()
                .unwrap_or_default()
                .to_string()
        })
        .collect()
}

#[tokio::test]
async fn live_compact_writes_a_user_line() {
    for (instruction, content) in [
        (Some("keep the greeting"), "/compact keep the greeting"),
        (None, "/compact"),
    ] {
        let fake = Fake::new();
        let cli = fake.claude(&[]);
        let mut live = started(&fake).await;

        live.run_command(&compact(instruction)).await.unwrap();
        let line = wait_sent(&cli, |l| l["type"] == "user").await;
        assert_eq!(
            line,
            json!({"type": "user", "message": {"role": "user", "content": content},
                   "parent_tool_use_id": null, "session_id": "default"})
        );
        assert_eq!(live.next_event().await, Some(SessionEvent::TurnStarted {}));
        assert_eq!(
            live.next_event().await,
            Some(SessionEvent::CompactStarted {
                trigger: Trigger::Manual
            })
        );

        // The CLI has ended: an error, and no event.
        live.kill();
        until_exited(&mut live).await;
        assert_eq!(
            live.run_command(&compact(instruction)).await,
            Err(DriverError::Exited)
        );
        assert_eq!(live.next_event().await, None);
    }
}

/// The marks of the turn of `/compact keep the greeting`, the fake printing `lines` on it.
async fn manual_compaction(lines: Vec<String>) -> Vec<String> {
    let fake = Fake::new();
    fake.claude(&[on_prompt(lines)]);
    let mut live = started(&fake).await;
    live.run_command(&compact(Some("keep the greeting")))
        .await
        .unwrap();
    let events = turn(&mut live).await;
    // The summary is not text of the turn.
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, SessionEvent::Text { .. })),
        "{events:?}"
    );
    compaction_marks(&events)
}

#[tokio::test]
async fn live_manual_compaction_events() {
    // probe/hub-claude-manual.jsonl lines 77-83 (Claude Code 2.1.345, the Hub's arguments),
    // de-identified. Its first line, `status` `compacting`, starts no automatic one.
    assert_eq!(
        manual_compaction(live_lines("compact_manual.jsonl")).await,
        [
            "turn_started",
            "compact_started:Manual",
            "compact_ended:true",
            "turn_ended:Done"
        ]
    );

    // probe/hub-claude-empty.jsonl lines 4-6, de-identified: nothing to compact.
    assert_eq!(
        manual_compaction(live_lines("compact_empty.jsonl")).await,
        [
            "turn_started",
            "compact_started:Manual",
            "compact_ended:false",
            "turn_ended:Error { message: \"Error: No messages to compact\" }"
        ]
    );

    // A CLI that sends no `compact_result`: the boundary ends it.
    let status = json!({"type": "system", "subtype": "status", "status": "compacting"});
    let boundary = json!({"type": "system", "subtype": "compact_boundary",
                          "compact_metadata": {"trigger": "manual"}});
    let result = json!({"type": "result", "subtype": "success", "is_error": false,
                        "result": ""});
    assert_eq!(
        manual_compaction(vec![
            status.to_string(),
            boundary.to_string(),
            result.to_string()
        ])
        .await,
        [
            "turn_started",
            "compact_started:Manual",
            "compact_ended:true",
            "turn_ended:Done"
        ]
    );

    // No signal of the compaction at all.
    assert_eq!(
        manual_compaction(vec![result.to_string()]).await,
        [
            "turn_started",
            "compact_started:Manual",
            "compact_ended:false",
            "turn_ended:Error { message: \"compaction did not finish\" }"
        ]
    );

    // probe/hub-claude-interrupt.jsonl lines 40 and 42-46, de-identified: interrupted while
    // it compacts (its control response was recorded as `h2`).
    let fake = Fake::new();
    let lines = live_lines("compact_interrupt.jsonl");
    claude_on(
        &fake,
        vec![
            ("\"type\":\"user\"".to_string(), vec![lines[0].clone()]),
            (ON_INTERRUPT.to_string(), answering(&lines[1..], "h2")),
        ],
    );
    let mut live = started(&fake).await;
    live.run_command(&compact(None)).await.unwrap();
    let mut reply = live.interrupt().await.unwrap();
    let events = turn(&mut live).await;
    assert_eq!(
        compaction_marks(&events),
        [
            "turn_started",
            "compact_started:Manual",
            "compact_ended:false",
            "turn_ended:Interrupted"
        ]
    );
    assert_eq!(reply.try_recv(), Ok(Ok(())));
}

/// The model the `init` of every compaction recording names; a session that starts with it is not
/// switched by one.
const COMPACTED_MODEL: &str = "claude-haiku-5-5";

/// The marks of the turn of a prompt, the fake printing the fixture `name` on it; and the
/// subtypes of the control requests the Hub wrote, once closed.
async fn prompted_compaction(name: &str) -> (Vec<String>, Vec<String>) {
    let fake = Fake::new();
    let (on, lines) = on_prompt(live_lines(name));
    let cli = claude_on(
        &fake,
        vec![(on.to_string(), lines), usage_rule(COMPACTED_MODEL)],
    );
    let mut live = started(&fake).await;
    live.prompt(&Prompt::from("Reply with OK only."))
        .await
        .unwrap();
    let marks = compaction_marks(&turn(&mut live).await);
    // A request asked for after the turn would be written by now.
    no_event(&mut live).await;
    rest_after_close(&mut live).await;
    (marks, control_subtypes(&cli))
}

#[tokio::test]
async fn live_auto_compaction_events() {
    // probe/claude-auto.jsonl lines 1-8 (Claude Code 2.1.345, `-p`), de-identified: the
    // compaction at the start of a turn.
    let (marks, requests) = prompted_compaction("compact_auto.jsonl").await;
    assert_eq!(
        marks,
        [
            "turn_started",
            "compact_started:Auto",
            "compact_ended:true",
            "usage",
            "turn_ended:Done"
        ]
    );
    // Its `result` has the usage: no `get_context_usage` after it.
    assert_eq!(
        requests,
        ["initialize", "get_context_usage", "get_settings"]
    );

    // probe/claude-auto-failed.jsonl lines 1-6, de-identified: the turn goes on.
    let (marks, _) = prompted_compaction("compact_auto_failed.jsonl").await;
    assert_eq!(
        marks,
        [
            "turn_started",
            "compact_started:Auto",
            "compact_ended:false",
            "usage",
            "turn_ended:Done"
        ]
    );

    // probe/hub-claude-auto-tools.jsonl lines 4-270 without the `stream_event`s but those of
    // lines 262-269 (the answer `DONE`), de-identified: three, between tool calls; the
    // `status` `requesting` lines are no events.
    let (marks, _) = prompted_compaction("compact_auto_tools.jsonl").await;
    assert_eq!(
        marks,
        [
            "turn_started",
            "tool_call",
            "tool_result",
            "tool_call",
            "tool_result",
            "compact_started:Auto",
            "compact_ended:true",
            "tool_call",
            "tool_result",
            "compact_started:Auto",
            "compact_ended:true",
            "tool_call",
            "tool_result",
            "tool_call",
            "tool_result",
            "compact_started:Auto",
            "compact_ended:true",
            "usage",
            "turn_ended:Done"
        ]
    );
}

#[tokio::test]
async fn live_compacting_outside_a_turn_is_ignored() {
    // The end of a turn, then a compaction's signals while no turn runs (the CLI started a
    // turn by itself as a `/compact` came), then that turn's `init`.
    let result = json!({"type": "result", "subtype": "success", "is_error": false,
                        "result": ""})
    .to_string();
    let lines = vec![
        init_line("claude-opus-5-5"),
        result.clone(),
        json!({"type": "system", "subtype": "status", "status": "compacting"}).to_string(),
        json!({"type": "system", "subtype": "status", "status": null,
               "compact_result": "success"})
        .to_string(),
        json!({"type": "system", "subtype": "compact_boundary",
               "compact_metadata": {"trigger": "manual"}})
        .to_string(),
        init_line("claude-opus-5-5"),
        result,
    ];
    let fake = Fake::new();
    claude_on(&fake, vec![("go.".to_string(), lines)]);
    let mut live = started(&fake).await;
    live.prompt(&Prompt::from("go.")).await.unwrap();
    let events = turns(&mut live, 2).await;
    assert_eq!(
        compaction_marks(&events),
        [
            "turn_started",
            "turn_ended:Done",
            "turn_started",
            "turn_ended:Done"
        ]
    );
}

/// The rule answering the `get_context_usage` after a manual compaction (`req_4_`: after the
/// three requests of the start), before the rule answering the start's.
fn usage_after_compaction_rule(out: Vec<String>) -> (String, Vec<String>) {
    ("\"req_4_".to_string(), out)
}

#[tokio::test]
async fn live_usage_after_a_manual_compaction() {
    // probe/claude-manual-usage.jsonl: 255874 before, 46397 after.
    let fake = Fake::new();
    let (_, after) = usage_answer_rule(json!({"model": "claude-haiku-5-5",
        "totalTokens": 46397, "maxTokens": 1000000, "rawMaxTokens": 1000000}));
    let cli = fake.claude_with(CliScript {
        replies: vec![
            init_rule(&[]),
            (
                "\"type\":\"user\"".to_string(),
                live_lines("compact_manual.jsonl"),
            ),
            usage_after_compaction_rule(after),
            usage_rule_with("claude-haiku-5-5", 255874, 1000000),
        ],
        ..CliScript::default()
    });
    let mut live = started(&fake).await;
    assert_eq!(
        live.next_event().await,
        Some(SessionEvent::Usage {
            used: 255874,
            size: 1000000
        })
    );
    live.run_command(&compact(Some("keep the greeting")))
        .await
        .unwrap();
    assert_eq!(
        turn(&mut live).await.last(),
        Some(&SessionEvent::TurnEnded(TurnEnd::Done))
    );
    assert_eq!(
        live.next_event().await,
        Some(SessionEvent::Usage {
            used: 46397,
            size: 1000000
        })
    );
    rest_after_close(&mut live).await;
    // The second `get_context_usage` after the user message.
    let kinds: Vec<String> = sent(&cli)
        .into_iter()
        .filter_map(|l| match l["type"].as_str() {
            Some("user") => Some("user".to_string()),
            Some("control_request") => l["request"]["subtype"].as_str().map(str::to_string),
            _ => None,
        })
        .collect();
    assert_eq!(
        kinds,
        [
            "initialize",
            "get_context_usage",
            "get_settings",
            "user",
            "get_context_usage"
        ]
    );
}

#[tokio::test]
async fn live_no_usage_after_a_manual_compaction() {
    // An error answer; and an answer without `rawMaxTokens` (the start's too): no `Usage`.
    let error = json!({"type": "control_response", "response": {
        "subtype": "error", "request_id": "__REQUEST__", "error": "no"}});
    for rules in [
        vec![
            init_rule(&[]),
            (
                "\"type\":\"user\"".to_string(),
                live_lines("compact_manual.jsonl"),
            ),
            usage_after_compaction_rule(vec![templated(&error)]),
            usage_rule_with("claude-haiku-5-5", 255874, 1000000),
        ],
        vec![
            init_rule(&[]),
            (
                "\"type\":\"user\"".to_string(),
                live_lines("compact_manual.jsonl"),
            ),
            usage_rule(COMPACTED_MODEL),
        ],
    ] {
        let with_start = rules.len() == 4;
        let fake = Fake::new();
        let cli = fake.claude_with(CliScript {
            replies: rules,
            ..CliScript::default()
        });
        let mut live = started(&fake).await;
        if with_start {
            assert!(matches!(
                live.next_event().await,
                Some(SessionEvent::Usage { used: 255874, .. })
            ));
        }
        live.run_command(&compact(None)).await.unwrap();
        assert_eq!(
            turn(&mut live).await.last(),
            Some(&SessionEvent::TurnEnded(TurnEnd::Done))
        );
        // The request is written (the next `next_event` writes it), and its answer is none.
        no_event(&mut live).await;
        wait_sent(&cli, |l| {
            l["request"]["subtype"] == "get_context_usage"
                && l["request_id"]
                    .as_str()
                    .is_some_and(|id| id.starts_with("req_4_"))
        })
        .await;
        assert_eq!(
            rest_after_close(&mut live).await,
            [SessionEvent::Exited { reason: None }]
        );
    }
}

#[tokio::test]
async fn live_no_usage_asked_after_other_compactions() {
    // Nothing to compact, and interrupted: no boundary.
    for (name, interrupt) in [
        ("compact_empty.jsonl", false),
        ("compact_interrupt.jsonl", true),
    ] {
        let fake = Fake::new();
        let lines = live_lines(name);
        let cli = if interrupt {
            claude_on(
                &fake,
                vec![
                    ("\"type\":\"user\"".to_string(), vec![lines[0].clone()]),
                    (ON_INTERRUPT.to_string(), answering(&lines[1..], "h2")),
                    usage_rule(COMPACTED_MODEL),
                ],
            )
        } else {
            let (on, lines) = on_prompt(lines);
            claude_on(
                &fake,
                vec![(on.to_string(), lines), usage_rule(COMPACTED_MODEL)],
            )
        };
        let mut live = started(&fake).await;
        live.run_command(&compact(None)).await.unwrap();
        if interrupt {
            live.interrupt().await.unwrap();
        }
        turn(&mut live).await;
        // A request asked for would be written by now.
        no_event(&mut live).await;
        rest_after_close(&mut live).await;
        let usages = control_subtypes(&cli)
            .iter()
            .filter(|s| *s == "get_context_usage")
            .count();
        assert_eq!(usages, 1, "{name}");
    }
    // Automatic: its `result` has the usage (see `live_auto_compaction_events`).
    let (_, requests) = prompted_compaction("compact_auto.jsonl").await;
    assert_eq!(
        requests,
        ["initialize", "get_context_usage", "get_settings"]
    );
}

#[tokio::test]
async fn live_picture_matches_history() {
    // probe/claude-probe11.jsonl lines 202, 204, 251, 253, 269 (Claude Code 2.1.345), session id
    // replaced
    let fake = Fake::new();
    fake.claude(&[on_prompt(live_lines("turn_picture.jsonl"))]);
    let mut live = started(&fake).await;

    live.prompt(&Prompt::from("請畫一張使用者登入流程圖"))
        .await
        .unwrap();
    let events = turn(&mut live).await;
    let live_tools: Vec<Item> = hub_agent_base::session::fold(&events)
        .into_iter()
        .filter(|item| matches!(item, Item::Tool { .. }))
        .collect();
    assert_eq!(live_tools, picture_items());

    let history_tools: Vec<Item> = transcript_items(&fixture("picture.jsonl"))
        .into_iter()
        .filter(|item| matches!(item, Item::Tool { .. }))
        .collect();
    assert_eq!(live_tools, history_tools);
}

/// The `AgentMcpSpec` of the PRD-24 tests, its guide file and draft folder under `root`.
fn agent_mcp(root: &Path) -> AgentMcpSpec {
    AgentMcpSpec {
        mcp_url: "http://127.0.0.1:7801/mcp".into(),
        key: format!("9f2c{}", "0".repeat(60)),
        guide_text: "# Alweice Hub\n\nline two\n".into(),
        guide_file: root.join("agent-guides").join("S1.md"),
        extra_dirs: vec![root.join("drafts").join("S1")],
        auto_allow: vec!["render_html".into()],
        allow_all: true,
    }
}

/// `args` with the `--mcp-config=` value parsed: the arguments with that value taken out, and
/// the value.
fn split_mcp_config(args: &[String]) -> (Vec<String>, Value) {
    let mut config = Value::Null;
    let rest = args
        .iter()
        .map(|arg| match arg.strip_prefix("--mcp-config=") {
            Some(json) => {
                config = serde_json::from_str(json).unwrap();
                "--mcp-config=".to_string()
            }
            None => arg.clone(),
        })
        .collect();
    (rest, config)
}

/// The `--mcp-config` value for `mcp`.
fn expected_mcp_config(mcp: &AgentMcpSpec) -> Value {
    json!({"mcpServers": {"alweice-hub": {
        "type": "http",
        "url": "http://127.0.0.1:7801/mcp",
        "headers": {"Authorization": format!("Bearer {}", mcp.key)},
        "timeout": 604_800_000,
    }}})
}

/// The arguments of a new session `id` started with `mcp`, the `--mcp-config=` value taken out.
fn new_args_with(id: &str, mcp: &AgentMcpSpec) -> Vec<String> {
    [
        "--output-format".to_string(),
        "stream-json".into(),
        "--verbose".into(),
        format!("--append-system-prompt-file={}", mcp.guide_file.display()),
        "--allowedTools=mcp__alweice-hub".into(),
        "--permission-prompt-tool=stdio".into(),
        "--permission-mode=auto".into(),
        format!("--session-id={id}"),
        "--settings".into(),
        "{\"showThinkingSummaries\":true}".into(),
        format!("--add-dir={}", mcp.extra_dirs[0].display()),
        "--mcp-config=".into(),
        "--include-partial-messages".into(),
        "--replay-user-messages".into(),
        "--input-format".into(),
        "stream-json".into(),
    ]
    .to_vec()
}

#[tokio::test]
async fn live_start_args_with_agent_mcp() {
    let root = PathBuf::from("C:/hub data");
    let mcp = agent_mcp(&root);

    // A new session.
    let new = args(Launch::New(ID), Some(&mcp), None);
    let (rest, config) = split_mcp_config(&new);
    assert_eq!(rest, new_args_with(ID, &mcp));
    assert_eq!(config, expected_mcp_config(&mcp));
    assert!(!new.iter().any(|a| a.starts_with("--strict-mcp-config")));
    // Without it, nothing changes.
    assert!(
        !args(Launch::New(ID), None, None)
            .iter()
            .any(|a| a.contains("mcp") || a.contains("add-dir") || a.contains("allowedTools"))
    );

    // Going on with a session: the same four, `--resume` for `--session-id`.
    let (rest, config) = split_mcp_config(&args(Launch::Resume(ID), Some(&mcp), None));
    let mut expected = new_args_with(ID, &mcp);
    expected[7] = format!("--resume={ID}");
    assert_eq!(rest, expected);
    assert_eq!(config, expected_mcp_config(&mcp));

    // Two tools among others that ask: one argument, joined with commas. Two folders: one argument each, in order.
    let two = AgentMcpSpec {
        auto_allow: vec!["a".into(), "b".into()],
        allow_all: false,
        extra_dirs: vec![root.join("d1"), root.join("d2")],
        ..mcp.clone()
    };
    let got = args(Launch::New(ID), Some(&two), None);
    assert_eq!(
        got[4],
        "--allowedTools=mcp__alweice-hub__a,mcp__alweice-hub__b"
    );
    let dirs: Vec<&String> = got.iter().filter(|a| a.starts_with("--add-dir")).collect();
    assert_eq!(
        dirs,
        [
            &format!("--add-dir={}", root.join("d1").display()),
            &format!("--add-dir={}", root.join("d2").display()),
        ]
    );

    // None to allow, no folders: no `--allowedTools`, no `--add-dir`.
    let none = AgentMcpSpec {
        auto_allow: Vec::new(),
        allow_all: false,
        extra_dirs: Vec::new(),
        ..mcp.clone()
    };
    let got = args(Launch::New(ID), Some(&none), None);
    assert!(
        !got.iter().any(|a| a.starts_with("--allowedTools")),
        "{got:?}"
    );
    assert!(!got.iter().any(|a| a.starts_with("--add-dir")), "{got:?}");
    assert!(
        got.iter()
            .any(|a| a.starts_with("--append-system-prompt-file="))
    );
    assert!(got.iter().any(|a| a.starts_with("--mcp-config=")));

    // Through the fake `claude` (a `.cmd` on Windows): the same arguments, the JSON intact.
    let fake = Fake::new();
    let cli = fake.claude(&[]);
    let mcp = agent_mcp(&fake.work.join("hub data"));
    let mut live = fake
        .start_with(None, None, Some(mcp.clone()))
        .await
        .unwrap();
    assert!(matches!(
        live.next_event().await,
        Some(SessionEvent::Ready { .. })
    ));
    let id = live.agent_session_id().to_string();
    let (rest, config) = split_mcp_config(&read_recording(&cli).unwrap().args);
    assert_eq!(rest, new_args_with(&id, &mcp));
    assert_eq!(config, expected_mcp_config(&mcp));
}

/// A dialog with Claude Code 2.1.356 (`dialog_*.jsonl`: PRD-49 recordings, de-identified and
/// shortened): each line with whether the Hub wrote it. Where a recording kept no text pieces or
/// no `init`, one was put where Claude Code sends it.
fn dialog(name: &str) -> Vec<(bool, Value)> {
    live_lines(name)
        .iter()
        .map(|line| {
            let mut line: Value = serde_json::from_str(line).unwrap();
            (line["way"] == ">", line["msg"].take())
        })
        .collect()
}

/// A session a recorded dialog is played through: what the Hub wrote then, it is asked to write
/// again; what Claude Code printed is read, with the ids of this session's own lines.
struct Player {
    _fake: Fake,
    cli: PathBuf,
    live: ClaudeLive,
    /// The recorded ids of the Hub's lines, and this session's.
    ids: Vec<(String, String)>,
    /// How many prompts were given while a turn ran.
    prompts: usize,
    /// The answers to the control requests, in the order they were sent.
    replies: Vec<Reply>,
}

impl Player {
    fn new() -> Player {
        let fake = Fake::new();
        let cli = fake.claude(&[]);
        let mut cmd = tokio::process::Command::new(&cli);
        cmd.current_dir(&fake.work);
        let live = ClaudeLive::new(
            StdioProcess::spawn(cmd).unwrap(),
            ID.to_string(),
            fake.account(),
            fake.work.clone(),
        );
        Player {
            _fake: fake,
            cli,
            live,
            ids: Vec::new(),
            prompts: 0,
            replies: Vec::new(),
        }
    }

    /// Reads `line` as if Claude Code had printed it.
    fn read(&mut self, line: &Value) {
        let mut line = line.to_string();
        for (recorded, own) in &self.ids {
            line = line.replace(&format!("\"{recorded}\""), &format!("\"{own}\""));
        }
        self.live.take_line(serde_json::from_str(&line).unwrap());
    }

    /// Gives the prompt `text` as `p<n>`; `recorded` stands for its `uuid` in the lines read.
    async fn add(&mut self, text: &str, recorded: &str) {
        self.prompts += 1;
        let id = format!("p{}", self.prompts);
        self.live
            .add_prompt(&id, &Prompt::from(text))
            .await
            .unwrap();
        let uuid = self.live.unread.back().unwrap().uuid.clone();
        self.ids.push((recorded.to_string(), uuid));
    }

    /// `send_now`; `recorded` stands for the id of its control request in the lines read.
    async fn send_now(&mut self, force: bool, recorded: &str) {
        let before: Vec<String> = self.live.pending.keys().cloned().collect();
        self.replies.push(self.live.send_now(force).await.unwrap());
        self.name_request(&before, recorded);
    }

    /// `interrupt`, as [`Player::send_now`].
    async fn stop(&mut self, recorded: &str) {
        let before: Vec<String> = self.live.pending.keys().cloned().collect();
        self.replies.push(self.live.interrupt().await.unwrap());
        self.name_request(&before, recorded);
    }

    fn name_request(&mut self, before: &[String], recorded: &str) {
        let id = self.live.pending.keys().find(|id| !before.contains(id));
        self.ids
            .push((recorded.to_string(), id.expect("a request").clone()));
    }

    async fn write(&mut self, line: &Value) {
        if line["type"] == "control_request" {
            let recorded = line["request_id"].as_str().unwrap();
            match line["request"]["subtype"].as_str() {
                Some("background_tasks") => self.send_now(false, recorded).await,
                Some("interrupt") if line["request"]["send_now"] == true => {
                    self.send_now(true, recorded).await;
                }
                Some("interrupt") => self.stop(recorded).await,
                other => panic!("{other:?}"),
            }
            return;
        }
        assert_eq!(line["type"], "user", "{line}");
        let text = line["message"]["content"].as_str().unwrap();
        if self.live.in_turn {
            self.add(text, line["uuid"].as_str().unwrap()).await;
        } else if text == "/compact" {
            self.live.run_command(&compact(None)).await.unwrap();
        } else {
            self.live.prompt(&Prompt::from(text)).await.unwrap();
        }
    }

    /// Plays `lines`; returns the marks of the events they gave.
    async fn play(&mut self, lines: &[(bool, Value)]) -> Vec<String> {
        for (by_hub, line) in lines {
            if *by_hub {
                self.write(line).await;
            } else {
                self.read(line);
            }
        }
        self.marks().await
    }

    /// The marks of the events waiting to be handed out.
    async fn marks(&mut self) -> Vec<String> {
        prompt_marks(&self.events().await)
    }

    /// Waits until the fake has read a line that `found` accepts; returns it. It keeps no record
    /// before it has started, which nothing else here waits for.
    async fn wait_sent(&self, found: impl Fn(&Value) -> bool) -> Value {
        let started = Instant::now();
        while read_recording(&self.cli).is_err() {
            assert!(started.elapsed() < Duration::from_secs(30), "not started");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        wait_sent(&self.cli, found).await
    }

    async fn events(&mut self) -> Vec<SessionEvent> {
        let mut events = Vec::new();
        while !self.live.queue.is_empty() {
            events.push(self.live.next_event().await.unwrap());
        }
        events
    }
}

/// Events as short marks, the pieces of one text as one; what the prompts have no part in
/// (usage, models, background work) left out.
fn prompt_marks(events: &[SessionEvent]) -> Vec<String> {
    let mut marks: Vec<String> = events
        .iter()
        .filter_map(|e| match e {
            SessionEvent::PromptTaken {
                prompt_id,
                mid_turn,
            } => Some(format!("taken:{prompt_id}:{mid_turn}")),
            SessionEvent::PromptDropped { prompt_id, reason } => {
                Some(format!("dropped:{prompt_id}:{reason:?}"))
            }
            SessionEvent::Text { .. } => Some("text".to_string()),
            SessionEvent::Request(_) => Some("request".to_string()),
            SessionEvent::RequestClosed { outcome, label, .. } => {
                Some(format!("closed:{outcome:?}:{label:?}"))
            }
            SessionEvent::ToolResult { ok, .. } => Some(format!("tool_result:{ok}")),
            SessionEvent::Usage { .. } => None,
            e => compaction_marks(std::slice::from_ref(e)).pop(),
        })
        .collect();
    marks.dedup_by(|a, b| a == "text" && b == "text");
    marks
}

fn lifecycle(uuid: &str, state: &str) -> Value {
    json!({"type": "command_lifecycle", "command_uuid": uuid, "state": state, "uuid": "x"})
}

fn done_result() -> Value {
    json!({"type": "result", "subtype": "success", "is_error": false})
}

#[tokio::test]
async fn live_add_prompt_is_read_in_order() {
    // The recording without its `background_tasks`: the command ends by itself.
    let lines: Vec<(bool, Value)> = dialog("dialog_three_unread.jsonl")
        .into_iter()
        .filter(|(_, l)| {
            !matches!(
                l["type"].as_str(),
                Some("control_request" | "control_response")
            ) && l["subtype"] != "background_tasks_changed"
                && l["subtype"] != "task_updated"
        })
        .collect();
    let mut player = Player::new();
    assert_eq!(
        player.play(&lines).await,
        [
            "turn_started",
            "tool_call",
            "tool_result:true",
            "taken:p1:true",
            "taken:p2:true",
            "taken:p3:true",
            "text",
            "turn_ended:Done"
        ]
    );

    player
        .wait_sent(|l| {
            l["message"]["content"]
                .as_str()
                .is_some_and(|text| text.starts_with("New message C"))
        })
        .await;
    let added = &sent(&player.cli)[1..];
    let uuids: Vec<&str> = added.iter().map(|l| l["uuid"].as_str().unwrap()).collect();
    assert_eq!(uuids.len(), 3);
    assert!(uuids.iter().all(|u| uuid::Uuid::parse_str(u).is_ok()));
    assert!(uuids[0] != uuids[1] && uuids[1] != uuids[2] && uuids[0] != uuids[2]);
    let messages = lines
        .iter()
        .filter(|(by_hub, _)| *by_hub)
        .skip(1)
        .map(|(_, l)| &l["message"]);
    for ((line, message), uuid) in added.iter().zip(messages).zip(&uuids) {
        assert_eq!(
            line,
            &json!({"type": "user", "message": message, "parent_tool_use_id": null,
                    "session_id": "default", "uuid": uuid})
        );
    }
}

#[tokio::test]
async fn live_prompt_taken_once() {
    // Through the fake CLI: its `{{uuid}}` is the one the Hub gave the line.
    let filled = |line: Value| line.to_string().replace("\"__UUID__\"", "{{uuid}}");
    let replay = || {
        filled(json!({"type": "user", "uuid": "__UUID__", "isReplay": true,
                      "parent_tool_use_id": null, "message": {"role": "user", "content": "m"}}))
    };
    let state = |state: &str| filled(lifecycle("__UUID__", state));
    for lines in [
        vec![replay(), state("started")],
        vec![state("started"), replay()],
        vec![replay()],
        vec![state("started")],
    ] {
        let fake = Fake::new();
        let mut out = vec![state("queued")];
        out.extend(lines.clone());
        out.extend([state("completed"), done_result().to_string()]);
        claude_on(
            &fake,
            vec![("go.".to_string(), vec![]), ("again.".to_string(), out)],
        );
        let mut live = started(&fake).await;
        live.prompt(&Prompt::from("go.")).await.unwrap();
        live.add_prompt("p1", &Prompt::from("again."))
            .await
            .unwrap();
        assert_eq!(
            prompt_marks(&turn(&mut live).await),
            ["turn_started", "taken:p1:true", "turn_ended:Done"],
            "{lines:?}"
        );
    }
}

#[tokio::test]
async fn live_unread_opens_the_next_turn() {
    let mut player = Player::new();
    assert_eq!(
        player.play(&dialog("dialog_unread_at_the_end.jsonl")).await,
        [
            "turn_started",
            "text",
            "turn_ended:Done",
            "turn_started",
            "taken:p1:false",
            "text",
            "turn_ended:Done"
        ]
    );
}

#[tokio::test]
async fn live_add_prompt_after_the_turn() {
    let mut player = Player::new();
    player.live.prompt(&Prompt::from("go.")).await.unwrap();
    // Read, but its `TurnEnded` not handed out yet.
    player.read(&done_result());
    player.add("again.", "A").await;
    player.read(&lifecycle("A", "queued"));
    player.read(&lifecycle("A", "started"));
    player.read(&json!({"type": "system", "subtype": "init"}));
    player.read(&done_result());
    assert_eq!(
        player.marks().await,
        [
            "turn_started",
            "turn_ended:Done",
            "turn_started",
            "taken:p1:false",
            "turn_ended:Done"
        ]
    );
}

#[tokio::test]
async fn live_add_prompt_waits_for_an_answer() {
    let lines = dialog("dialog_question.jsonl");
    let answered = lines
        .iter()
        .position(|(by_hub, l)| *by_hub && l["type"] == "control_response")
        .unwrap();
    let mut player = Player::new();
    assert_eq!(
        player.play(&lines[..answered]).await,
        ["turn_started", "tool_call", "request"]
    );
    let request_id = player.live.requests.keys().next().unwrap().clone();

    let picked = answers(&[("0", &["0"])]);
    player.live.answer(&request_id, picked).await.unwrap();
    assert_eq!(
        player.play(&lines[answered + 1..]).await,
        [
            "closed:Answered:Some(\"Tea\")",
            "tool_result:false",
            "taken:p1:true",
            "text",
            "turn_ended:Done"
        ]
    );
}

#[tokio::test]
async fn live_old_cli_reads_at_the_end() {
    let mut player = Player::new();
    player.live.prompt(&Prompt::from("go.")).await.unwrap();
    player.add("one", "A").await;
    player.add("two", "B").await;
    player.read(&done_result());
    assert_eq!(
        player.marks().await,
        [
            "turn_started",
            "taken:p1:true",
            "taken:p2:true",
            "turn_ended:Done"
        ]
    );
    // Given after the turn: it opened the one that ends next.
    player.add("three", "C").await;
    player.read(&json!({"type": "system", "subtype": "init"}));
    player.read(&done_result());
    assert_eq!(
        player.marks().await,
        ["turn_started", "taken:p3:false", "turn_ended:Done"]
    );

    // A CLI that tells: still unread, and read later.
    let mut player = Player::new();
    player.live.prompt(&Prompt::from("go.")).await.unwrap();
    player.add("one", "A").await;
    player.read(&lifecycle("A", "queued"));
    player.read(&done_result());
    assert_eq!(player.marks().await, ["turn_started", "turn_ended:Done"]);
    player.read(&lifecycle("A", "started"));
    assert_eq!(player.marks().await, ["turn_started", "taken:p1:false"]);
}

#[tokio::test]
async fn live_add_prompt_while_compacting() {
    let mut player = Player::new();
    assert_eq!(
        player.play(&dialog("dialog_compacting.jsonl")).await,
        [
            "turn_started",
            "compact_started:Manual",
            "compact_ended:true",
            "turn_ended:Done",
            "turn_started",
            "taken:p1:false",
            "text",
            "turn_ended:Done"
        ]
    );
}

#[tokio::test]
async fn live_prompt_dropped_by_the_cli() {
    for state in ["cancelled", "discarded", "completed"] {
        let mut player = Player::new();
        player.live.prompt(&Prompt::from("go.")).await.unwrap();
        player.add("one", "A").await;
        player.read(&lifecycle("A", "queued"));
        player.read(&lifecycle("A", state));
        player.read(&lifecycle("A", "started"));
        player.read(&done_result());
        assert_eq!(
            player.marks().await,
            [
                "turn_started",
                "dropped:p1:Some(\"Claude Code dropped this message\")",
                "turn_ended:Done"
            ],
            "{state}"
        );
    }
}

/// The `request` of each control request the fake has read, once it read one like `last`; without
/// the `get_settings` that follow the model a recording's `init` names.
async fn requests_until(player: &Player, last: &Value) -> Vec<Value> {
    player.wait_sent(|l| l["request"] == *last).await;
    sent(&player.cli)
        .into_iter()
        .filter(|l| l["type"] == "control_request")
        .map(|l| l["request"].clone())
        .filter(|request| request["subtype"] != "get_settings")
        .collect()
}

fn position(lines: &[(bool, Value)], found: impl Fn(&Value) -> bool) -> usize {
    lines.iter().position(|(_, l)| found(l)).unwrap()
}

#[tokio::test]
async fn live_send_now_moves_to_the_background() {
    let lines = dialog("dialog_three_unread.jsonl");
    let answer = position(&lines, |l| l["type"] == "control_response");
    let mut player = Player::new();
    assert_eq!(
        player.play(&lines[..answer]).await,
        ["turn_started", "tool_call"]
    );
    assert!(player.replies[0].try_recv().is_err(), "answered too early");

    player.play(&lines[answer..=answer]).await;
    assert_eq!(player.replies[0].try_recv(), Ok(Ok(())));
    for (_, line) in &lines[answer + 1..] {
        player.read(line);
    }
    let events = player.events().await;
    assert_eq!(
        prompt_marks(&events),
        [
            "tool_result:true",
            "taken:p1:true",
            "taken:p2:true",
            "taken:p3:true",
            "text",
            "turn_ended:Done"
        ]
    );
    let output = tool_outputs(&events).remove(0);
    assert!(
        output.starts_with("Command was manually backgrounded by user with ID: bjgs05v8a."),
        "{output}"
    );
    let request = json!({"subtype": "background_tasks"});
    assert_eq!(
        requests_until(&player, &request).await,
        std::slice::from_ref(&request)
    );
}

fn tool_outputs(events: &[SessionEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            SessionEvent::ToolResult { output, .. } => Some(output.clone().unwrap_or_default()),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn live_send_now_stops_the_answer() {
    let lines = dialog("dialog_send_now_answer.jsonl");
    let read = position(&lines, |l| {
        l["state"] == "started" && l["command_uuid"].as_str().unwrap().starts_with("8552")
    });
    let mut player = Player::new();
    // The `result` of what was stopped is among these.
    assert_eq!(player.play(&lines[..read]).await, ["turn_started", "text"]);
    assert_eq!(player.replies[0].try_recv(), Ok(Ok(())));
    assert_eq!(
        player.play(&lines[read..]).await,
        ["taken:p1:true", "text", "turn_ended:Done"]
    );
    let request = json!({"subtype": "interrupt", "send_now": true});
    assert_eq!(
        requests_until(&player, &request).await,
        std::slice::from_ref(&request)
    );
}

#[tokio::test]
async fn live_send_now_stops_a_tool() {
    let lines = dialog("dialog_send_now_tool.jsonl");
    let mut player = Player::new();
    for (by_hub, line) in &lines {
        if *by_hub {
            player.write(line).await;
        } else {
            player.read(line);
        }
    }
    let events = player.events().await;
    // `background_tasks` came first and moved nothing.
    assert_eq!(
        prompt_marks(&events),
        [
            "turn_started",
            "tool_call",
            "tool_result:true",
            "tool_call",
            "tool_result:false",
            "taken:p1:true",
            "text",
            "turn_ended:Done"
        ]
    );
    let outputs = tool_outputs(&events);
    assert!(!outputs[0].contains("Stopped to read your message"));
    let (before, last) = outputs[1].rsplit_once('\n').unwrap();
    assert_eq!(last, "Stopped to read your message");
    assert!(before.starts_with("The user doesn't want to proceed"));
    // What the step had used is still told.
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, SessionEvent::Usage { .. }))
            .count(),
        2
    );
}

#[tokio::test]
async fn live_send_now_closes_the_request() {
    let lines = dialog("dialog_question.jsonl");
    let answered = position(&lines, |l| l["type"] == "control_response");
    let mut player = Player::new();
    player.play(&lines[..answered]).await;

    player.send_now(false, "bg").await;
    assert_eq!(player.marks().await, ["closed:Cancelled:None"]);
    player.read(&json!({"type": "control_response", "response": {
        "subtype": "success", "request_id": "bg", "response": {}}}));
    assert_eq!(
        player.play(&lines[answered + 1..]).await,
        [
            "tool_result:false",
            "taken:p1:true",
            "text",
            "turn_ended:Done"
        ]
    );
    // The recorded answer, before the request.
    player
        .wait_sent(|l| l["request"]["subtype"] == "background_tasks")
        .await;
    let written = sent(&player.cli);
    assert_eq!(written.len(), 4);
    assert_eq!(written[2], lines[answered].1);
}

#[tokio::test]
async fn live_send_now_errors() {
    let mut player = Player::new();
    assert!(player.live.can_send_now());
    player.live.prompt(&Prompt::from("go.")).await.unwrap();
    // Nothing unread: done, and nothing written.
    for force in [false, true] {
        let mut reply = player.live.send_now(force).await.unwrap();
        assert_eq!(reply.try_recv(), Ok(Ok(())));
    }
    player.add("one", "A").await;
    player.wait_sent(|l| l["message"]["content"] == "one").await;
    assert_eq!(sent(&player.cli).len(), 2);

    // Refused, both ways: the turn ends as it would have.
    for force in [false, true] {
        player.send_now(force, "now").await;
        player.read(&json!({"type": "control_response", "response": {
            "subtype": "error", "request_id": "now", "error": "cannot"}}));
        player.ids.pop();
        let mut reply = player.replies.pop().unwrap();
        assert_eq!(
            reply.try_recv(),
            Ok(Err(DriverError::Rejected("cannot".to_string())))
        );
    }
    player.read(&lifecycle("A", "queued"));
    player.read(&done_result());
    assert_eq!(player.marks().await, ["turn_started", "turn_ended:Done"]);

    player.live.kill();
    while player.live.next_event().await.is_some() {}
    for force in [false, true] {
        assert_eq!(
            player.live.send_now(force).await.err(),
            Some(DriverError::Exited)
        );
    }
}

#[tokio::test]
async fn live_send_now_with_nothing_left_to_read_ends_the_turn() {
    let lines = dialog("dialog_send_now_answer.jsonl");
    let result = position(&lines, |l| l["type"] == "result");
    let dropped = "dropped:p1:Some(\"Claude Code dropped this message\")";
    // The prompt is given up before the `result` of what was stopped, and after it.
    for before in [true, false] {
        let mut player = Player::new();
        player.play(&lines[..result]).await;
        let uuid = player.live.unread[0].uuid.clone();
        if before {
            player.read(&lifecycle(&uuid, "discarded"));
            player.read(&lines[result].1);
        } else {
            player.read(&lines[result].1);
            assert_eq!(player.marks().await, Vec::<String>::new());
            player.read(&lifecycle(&uuid, "discarded"));
        }
        assert_eq!(player.marks().await, [dropped, "turn_ended:Interrupted"]);
        assert!(!player.live.in_turn);
    }
}

/// Claude Code's answer to the interrupt `id`, which cancelled `cancelled`.
fn stop_answer(id: &str, cancelled: &[&str]) -> Value {
    json!({"type": "control_response", "response": {"subtype": "success", "request_id": id,
        "response": {"still_queued": [], "cancelled": cancelled}}})
}

#[tokio::test]
async fn live_stop_wins_over_send_now() {
    let lines = dialog("dialog_send_now_answer.jsonl");
    let result = position(&lines, |l| l["type"] == "result");
    let mut player = Player::new();
    player.play(&lines[..result]).await;
    let uuid = player.live.unread[0].uuid.clone();

    player.stop("stop").await;
    player.read(&lines[result].1);
    player.read(&lifecycle(&uuid, "cancelled"));
    player.read(&stop_answer("stop", &[&uuid]));
    assert_eq!(
        player.marks().await,
        ["turn_ended:Interrupted", "dropped:p1:None"]
    );

    // Pressed once the `result` of what was stopped is read: no other comes to end the turn.
    let mut player = Player::new();
    player.play(&lines[..=result]).await;
    let uuid = player.live.unread[0].uuid.clone();
    player.stop("stop").await;
    player.read(&lifecycle(&uuid, "cancelled"));
    player.read(&stop_answer("stop", &[&uuid]));
    assert_eq!(
        player.marks().await,
        ["dropped:p1:None", "turn_ended:Interrupted"]
    );
    player.live.prompt(&Prompt::from("go.")).await.unwrap();
    player.read(&done_result());
    assert_eq!(player.marks().await, ["turn_started", "turn_ended:Done"]);
}

#[tokio::test]
async fn live_interrupt_cancels_unread() {
    let lines = dialog("dialog_stop.jsonl");
    let all = [
        "turn_started",
        "tool_call",
        "dropped:p1:None",
        "dropped:p2:None",
        "dropped:p3:None",
        "tool_result:false",
        "turn_ended:Interrupted",
    ];
    // As recorded, and told only by the answer or only by the prompts' own lines.
    let is_line = |l: &Value| l["state"] == "cancelled";
    let is_answer = |l: &Value| l["type"] == "control_response";
    let last = lines.len() - 1;
    for left_out in [None, Some(true), Some(false)] {
        let lines: Vec<(bool, Value)> = lines[..last]
            .iter()
            .cloned()
            .map(|(by_hub, mut l)| {
                if left_out == Some(false) && is_answer(&l) {
                    l["response"]["response"] = json!({});
                }
                (by_hub, l)
            })
            .filter(|(_, l)| left_out != Some(true) || !is_line(l))
            .collect();
        let mut player = Player::new();
        assert_eq!(player.play(&lines).await, all, "{left_out:?}");
        assert_eq!(player.replies[0].try_recv(), Ok(Ok(())));
    }

    let mut player = Player::new();
    player.play(&lines).await;
    let request = json!({"subtype": "interrupt", "cancel_queued": true});
    assert_eq!(
        requests_until(&player, &request).await,
        std::slice::from_ref(&request)
    );
}

#[tokio::test]
async fn live_interrupt_between_turns() {
    // Unread, and the turn it was given in has ended.
    let unread = async || {
        let mut player = Player::new();
        player.live.prompt(&Prompt::from("go.")).await.unwrap();
        player.add("one", "A").await;
        player.read(&lifecycle("A", "queued"));
        player.read(&done_result());
        player.marks().await;
        player.stop("stop").await;
        player
    };
    // Taken back in time: no turn.
    let mut player = unread().await;
    player.read(&lifecycle("A", "cancelled"));
    player.read(&stop_answer("stop", &["A"]));
    assert_eq!(player.marks().await, ["dropped:p1:None"]);

    // Read before Claude Code saw the Stop: that turn is the one stopped.
    let mut player = unread().await;
    player.read(&lifecycle("A", "started"));
    player.read(&stop_answer("stop", &[]));
    player.read(&json!({"type": "result", "subtype": "error_during_execution", "is_error": true}));
    assert_eq!(
        player.marks().await,
        ["turn_started", "taken:p1:false", "turn_ended:Interrupted"]
    );
}

#[tokio::test]
async fn live_failed_interrupt_keeps_unread() {
    let mut player = Player::new();
    player.live.prompt(&Prompt::from("go.")).await.unwrap();
    player.add("one", "A").await;
    player.add("two", "B").await;
    player.read(&lifecycle("A", "queued"));
    player.read(&lifecycle("B", "queued"));
    player.stop("stop").await;
    player.read(&json!({"type": "control_response", "response": {
        "subtype": "error", "request_id": "stop", "error": "cannot"}}));
    assert_eq!(
        player.replies[0].try_recv(),
        Ok(Err(DriverError::Rejected("cannot".to_string())))
    );
    assert_eq!(player.marks().await, ["turn_started"]);
    player.read(&lifecycle("A", "started"));
    // Given up later, but not by that Stop.
    player.read(&lifecycle("B", "discarded"));
    assert_eq!(
        player.marks().await,
        [
            "taken:p1:true",
            "dropped:p2:Some(\"Claude Code dropped this message\")"
        ]
    );
}

#[tokio::test]
async fn live_send_now_twice_stays_in_the_turn() {
    let lines = dialog("dialog_send_now_answer.jsonl");
    let result = position(&lines, |l| l["type"] == "result");
    // Asked again before the `result` of what the first one stopped, and after it.
    for before in [true, false] {
        let mut player = Player::new();
        player.play(&lines[..result]).await;
        if before {
            player.send_now(true, "again").await;
        }
        player.read(&lines[result].1);
        if !before {
            player.send_now(true, "again").await;
        }
        // Nothing runs any more by then.
        player.read(&json!({"type": "control_response", "response": {
            "subtype": "success", "request_id": "again", "response": {"still_queued": []}}}));
        assert_eq!(
            player.play(&lines[result + 1..]).await,
            ["taken:p1:true", "text", "turn_ended:Done"]
        );
    }
}

/// A turn with a tool running and the unread prompt `p1` (`A`), whose `send_now(true)` was
/// answered `delivering`. Handwritten, as are the lines the tests read after it: from the
/// protocol text inside Claude Code 2.1.356, never recorded.
async fn delivering() -> Player {
    let mut player = Player::new();
    player.live.prompt(&Prompt::from("go.")).await.unwrap();
    player.read(
        &json!({"type": "assistant", "parent_tool_use_id": null, "message": {
        "id": "m", "content": [{"type": "tool_use", "id": "t", "name": "Bash", "input": {}}]}}),
    );
    player.add("one", "A").await;
    player.read(&lifecycle("A", "queued"));
    player.send_now(true, "now").await;
    player.read(&json!({"type": "control_response", "response": {
        "subtype": "success", "request_id": "now",
        "response": {"still_queued": ["A"], "send_now": "delivering"}}}));
    assert_eq!(player.replies[0].try_recv(), Ok(Ok(())));
    assert_eq!(player.marks().await, ["turn_started", "tool_call"]);
    player
}

fn failed_tool() -> Value {
    json!({"type": "user", "parent_tool_use_id": null, "message": {"role": "user", "content": [
        {"type": "tool_result", "tool_use_id": "t", "content": "rejected", "is_error": true}]}})
}

fn aborted_result() -> Value {
    json!({"type": "result", "subtype": "error_during_execution", "is_error": true,
           "terminal_reason": "aborted_tools"})
}

#[tokio::test]
async fn live_send_now_stops_later() {
    let mut player = delivering().await;
    player.read(&failed_tool());
    player.read(&aborted_result());
    player.read(&lifecycle("A", "started"));
    player.read(&json!({"type": "system", "subtype": "init"}));
    player.read(&done_result());
    let events = player.events().await;
    assert_eq!(
        prompt_marks(&events),
        ["tool_result:false", "taken:p1:true", "turn_ended:Done"]
    );
    // Not told why: it may have failed by itself.
    assert_eq!(tool_outputs(&events), ["rejected"]);

    // Ended by itself instead: the turn's end, and the prompt opens the next.
    let mut player = delivering().await;
    player.read(&done_result());
    player.read(&lifecycle("A", "started"));
    player.read(&aborted_result());
    assert_eq!(
        player.marks().await,
        [
            "turn_ended:Done",
            "turn_started",
            "taken:p1:false",
            "turn_ended:Error { message: \"error_during_execution\" }"
        ]
    );
}

#[tokio::test]
async fn live_send_now_delivered_in_the_turn() {
    let mut player = delivering().await;
    player.read(&lifecycle("A", "started"));
    player.read(&done_result());
    assert_eq!(player.marks().await, ["taken:p1:true", "turn_ended:Done"]);

    // What came of that `send_now` is over: with another prompt unread, a later abort is the
    // end of its turn.
    player.live.prompt(&Prompt::from("again.")).await.unwrap();
    player.add("two", "B").await;
    player.read(&aborted_result());
    assert_eq!(
        player.marks().await,
        [
            "turn_started",
            "turn_ended:Error { message: \"error_during_execution\" }"
        ]
    );

    // Over in the same turn too, once it was read or dropped.
    for state in ["started", "discarded"] {
        let mut player = delivering().await;
        player.read(&lifecycle("A", state));
        player.add("two", "B").await;
        player.read(&aborted_result());
        assert_eq!(
            player.marks().await.last().unwrap(),
            "turn_ended:Error { message: \"error_during_execution\" }",
            "{state}"
        );
    }
}

#[tokio::test]
async fn live_stop_after_delivering() {
    let mut player = delivering().await;
    player.stop("stop").await;
    player.read(&lifecycle("A", "cancelled"));
    player.read(&stop_answer("stop", &["A"]));
    player.read(&aborted_result());
    assert_eq!(
        player.marks().await,
        ["dropped:p1:None", "turn_ended:Interrupted"]
    );

    // The `result` before the prompt is given up.
    let mut player = delivering().await;
    player.stop("stop").await;
    player.read(&aborted_result());
    player.read(&stop_answer("stop", &["A"]));
    assert_eq!(
        player.marks().await,
        ["turn_ended:Interrupted", "dropped:p1:None"]
    );
}

#[tokio::test]
async fn live_interrupt_cancels_only_with_unread() {
    let plain = json!({"subtype": "interrupt"});
    let cancels = json!({"subtype": "interrupt", "cancel_queued": true});

    let mut player = Player::new();
    player.live.prompt(&Prompt::from("go.")).await.unwrap();
    player.add("one", "A").await;
    player.stop("stop").await;
    assert_eq!(requests_until(&player, &cancels).await, [cancels]);

    // Given, but read by then.
    let mut player = Player::new();
    player.live.prompt(&Prompt::from("go.")).await.unwrap();
    player.add("one", "A").await;
    player.read(&lifecycle("A", "started"));
    player.stop("stop").await;
    assert_eq!(requests_until(&player, &plain).await, [plain]);
}

#[tokio::test]
async fn live_pictures_go_before_the_text() {
    let fake = Fake::new();
    let cli = fake.claude(&[]);
    let mut live = started(&fake).await;
    let content = |text: &str| {
        json!([
            {"type": "image",
             "source": {"type": "base64", "media_type": "image/png", "data": "AAAA"}},
            {"type": "image",
             "source": {"type": "base64", "media_type": "image/jpeg", "data": "BBBB"}},
            {"type": "text", "text": text},
        ])
    };
    let sent_with = async |text: &str| {
        wait_sent(&cli, |l| {
            l["type"] == "user" && l["message"]["content"][2]["text"] == text
        })
        .await
    };

    let prompt = with_two_pictures("what is this");
    live.prompt(&prompt).await.unwrap();
    assert_eq!(
        sent_with(&prompt.text).await,
        json!({"type": "user", "message": {"role": "user", "content": content(&prompt.text)},
               "parent_tool_use_id": null, "session_id": "default"})
    );
    // While that turn runs, and with nothing typed.
    let prompt = with_two_pictures("");
    live.add_prompt("p2", &prompt).await.unwrap();
    let line = sent_with(&prompt.text).await;
    assert_eq!(line["message"]["content"], content(&prompt.text));
    assert!(line["uuid"].is_string());
}

/// `args` with the value of `--settings` parsed: the arguments with that value taken out, and
/// the value.
fn split_settings(args: &[String]) -> (Vec<String>, Value) {
    let at = args.iter().position(|arg| arg == "--settings").unwrap() + 1;
    let mut rest = args.to_vec();
    let settings = rest.remove(at);
    (rest, serde_json::from_str(&settings).unwrap())
}

#[tokio::test]
async fn live_start_args_with_plugins() {
    let fake = Fake::new();
    let cli = fake.claude(&[]);
    let on_and_off = plugin_switches(&fake.home);
    let none = PluginSwitches {
        switches: Default::default(),
        ..on_and_off.clone()
    };
    session_file(
        &fake.account(),
        &fake.work,
        ID,
        &fixture_in("compact.jsonl", &fake.work.to_string_lossy(), ID),
    );
    let mcp = agent_mcp(&fake.work.join("hub data"));
    for (resume, agent_mcp) in [(None, None), (Some(ID), None), (None, Some(mcp))] {
        let spec = StartSpec {
            agent_mcp: agent_mcp.clone(),
            ..fake.spec(resume)
        };
        let live = fake
            .start_spec(
                None,
                StartSpec {
                    plugins: Some(on_and_off.clone()),
                    ..spec
                },
            )
            .await
            .unwrap();
        let id = live.agent_session_id().to_string();
        let launch = match resume {
            None => Launch::New(&id),
            Some(_) => Launch::Resume(&id),
        };
        let before = args(launch, agent_mcp.as_ref(), None);
        // Through the fake `claude` (a `.cmd` on Windows): the JSON arrives intact.
        let (rest, settings) = split_settings(&read_recording(&cli).unwrap().args);
        assert_eq!(rest, split_settings(&before).0);
        assert_eq!(
            settings,
            json!({
                "showThinkingSummaries": true,
                "enabledPlugins": {
                    "jira@alweice-hub-1a2b": false,
                    "jenkins@alweice-hub-1a2b": true,
                },
            })
        );
        // No switches: as without any.
        assert_eq!(args(launch, agent_mcp.as_ref(), Some(&none)), before);
    }
}

#[tokio::test]
async fn live_plugins_leave_the_project_alone() {
    let fake = Fake::new();
    fake.claude(&[]);
    write_project_settings(&fake.work);
    let before = tree(&fake.work);
    let spec = StartSpec {
        plugins: Some(plugin_switches(&fake.home)),
        ..fake.spec(None)
    };
    let _live = fake.start_spec(None, spec).await.unwrap();
    assert_eq!(tree(&fake.work), before);
}

/// Variables with values that something on the way could change.
fn variables() -> Variables {
    let all = [
        ("FAKE_TOKEN", "fake a=b;c %FAKE_TOKEN% \"q\" \\"),
        ("FAKE_NAME", "\u{8b8a}\u{6578}"),
    ];
    Variables(all.map(|(name, value)| (name.into(), value.into())).into())
}

fn assert_given(env: &BTreeMap<String, String>) {
    for (name, value) in variables().0 {
        assert_eq!(env.get(&name), Some(&value), "{name}");
    }
}

#[tokio::test]
async fn live_start_with_variables() {
    let fake = Fake::new();
    let cli = fake.claude(&[]);
    session_file(
        &fake.account(),
        &fake.work,
        ID,
        &fixture_in("compact.jsonl", &fake.work.to_string_lossy(), ID),
    );
    let other = fake.home.join(".claude-work");
    std::fs::create_dir_all(&other).unwrap();
    // The last ones are the Hub's to decide.
    let mut given = variables();
    for name in ["CLAUDE_CONFIG_DIR", "CLAUDE_CODE_ENTRYPOINT", "CLAUDECODE"] {
        given.0.insert(name.into(), "fake".into());
    }
    for (dir, resume) in [(None, None), (None, Some(ID)), (Some(&other), None)] {
        let spec = StartSpec {
            variables: given.clone(),
            ..fake.spec(resume)
        };
        let live = fake.start_spec(dir.map(PathBuf::as_path), spec).await;
        let recording = read_recording(&cli).unwrap();
        drop(live.unwrap());
        assert_given(&recording.env);
        let get = |name: &str| recording.env.get(name).map(String::as_str);
        assert_eq!(
            get("CLAUDE_CONFIG_DIR"),
            dir.map(|dir| dir.to_str().unwrap())
        );
        assert_eq!(get("CLAUDE_CODE_ENTRYPOINT"), Some("local-agent"));
        assert_eq!(get("CLAUDECODE"), None);
        // Others can read a command line.
        assert!(!recording.args.concat().contains("fake"));
    }
}
