//! The live agy session against a fake `agy` (`write_recording_cli`), its answers taken from
//! what agy 1.5.27 printed (`tests/fixtures/agy/live/`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hub_agent_base::adapters::testing::{
    NOT_TEAM_CALLS, assert_gone, assert_team_card, picture_line, plugin_switches, team_calls, tree,
    with_two_pictures, write_project_settings,
};
use hub_agent_base::plugins::{MARKER_FILE, Marker};
use hub_agent_base::session::{
    AgentCtx, AgentMcpSpec, Answer, Choice, DriverError, ExistingSession, HubCommand, Item,
    LiveSession, OptionRole, PictureCall, PictureShown, PluginSwitches, Prompt, Request,
    RequestKind, RequestOption, RequestOutcome, SessionDriver, SessionEvent, StartSpec, ToolDiff,
    ToolKind, Trigger, TurnEnd, Variables,
};
use hub_agent_base::{AgentEnv, AgentKind};
use hub_platform::testing::{CliScript, read_recording, write_recording_cli};
use serde_json::{Value, json};
use tempfile::TempDir;

use super::super::Agy;
use super::super::sessions::Updates;
use super::super::tests::{
    INIT_RESULT, PICTURE_ID, PICTURE_PATH, PICTURE_REFUSED, PICTURE_TITLE, agy_picture_items,
    early_exit_agy, init_rule, plain_items, recorded, slash_drive,
};
use super::super::tools::relative_to;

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
    /// `session/load` with the fixtures (already in auto mode, so the start sends no
    /// `session/set_mode`), then by `rules`.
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
            vec![result_of(&in_auto(self.json("session_new.json")))],
        ));
        let mut load = self.jsonl("load_replay.jsonl");
        load.push(result_of(&in_auto(self.json("session_load.json"))));
        all.push(on("session/load", load));
        all
    }

    fn agy_with(&self, script: CliScript) -> PathBuf {
        write_recording_cli(&self.bin, Agy.executable(), &script).unwrap()
    }

    async fn start(&self, resume: Option<&str>) -> Result<Box<dyn LiveSession>, DriverError> {
        self.start_with(resume, None).await
    }

    /// `start` given the Hub's MCP endpoint `agent_mcp`.
    async fn start_with(
        &self,
        resume: Option<&str>,
        agent_mcp: Option<AgentMcpSpec>,
    ) -> Result<Box<dyn LiveSession>, DriverError> {
        self.start_switched(resume, agent_mcp, None).await
    }

    async fn start_switched(
        &self,
        resume: Option<&str>,
        agent_mcp: Option<AgentMcpSpec>,
        plugins: Option<PluginSwitches>,
    ) -> Result<Box<dyn LiveSession>, DriverError> {
        self.start_spec(StartSpec {
            cwd: self.work.clone(),
            resume: resume.map(str::to_string),
            agent_mcp,
            plugins,
            variables: Variables::default(),
        })
        .await
    }

    async fn start_spec(&self, spec: StartSpec) -> Result<Box<dyn LiveSession>, DriverError> {
        let env = self.env();
        let ctx = AgentCtx {
            env: &env,
            dir: None,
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

/// A `session/new` or `session/load` result with auto mode current.
fn in_auto(mut result: Value) -> Value {
    result["modes"]["currentModeId"] = json!("auto");
    result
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
            choice("gemini-4-neon", "Gemini 4 Neon"),
            choice("gemini-4-carbon", "Gemini 4 Carbon"),
            choice("gemini-4-hydrogen", "Gemini 4 Hydrogen"),
            choice("gemini-pro-orchestrator-neon", "Orchestrator (Neon)"),
            choice("gemini-pro-orchestrator", "Orchestrator (Carbon)"),
            choice("gemini-pro-orchestrator-argon", "Orchestrator (Argon)"),
            choice("claude-opus-5-5", "Claude Opus 5.5"),
            choice("claude-sonnet-5-5", "Claude Sonnet 5.5"),
        ],
        model: Some("gemini-4-neon".to_string()),
        modes: vec![
            choice("default", "Default"),
            choice("accept-edits", "Accept edits"),
            choice("auto", "Auto"),
            choice("plan", "Plan"),
        ],
        mode: Some("auto".to_string()),
        efforts: fixture_efforts(),
        effort: Some("high".to_string()),
    }
}

/// The efforts of the fixtures, by agy's own names.
fn fixture_efforts() -> Vec<Choice> {
    vec![
        choice("low", "Low"),
        choice("medium", "Medium"),
        choice("high", "High"),
        choice("xhigh", "Extra"),
    ]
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
            efforts: vec![],
            effort: None,
        })
    );
}

/// The mode of the first event, a `Ready`.
async fn ready_mode(live: &mut Box<dyn LiveSession>) -> Option<String> {
    match live.next_event().await {
        Some(SessionEvent::Ready { mode, .. }) => mode,
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn live_start_switches_to_auto_mode() {
    // Started in another mode (as recorded): switched before `Ready`.
    let fake = Fake::new();
    let cli = fake.agy(vec![
        on(
            "session/new",
            vec![result_of(&fake.json("session_new.json"))],
        ),
        on("session/set_mode", vec![result_of(&json!({}))]),
    ]);
    let mut live = fake.start(None).await.unwrap();
    assert_eq!(ready_mode(&mut live).await.as_deref(), Some("auto"));
    let sent = recorded(&cli);
    assert_eq!(
        request(&sent, "session/set_mode")["params"],
        json!({"sessionId": ID, "modeId": "auto"})
    );

    // agy refusing the switch keeps its own mode.
    let fake = Fake::new();
    fake.agy(vec![
        on(
            "session/new",
            vec![result_of(&fake.json("session_new.json"))],
        ),
        on("session/set_mode", vec![error_of("no such mode")]),
    ]);
    let mut live = fake.start(None).await.unwrap();
    assert_eq!(ready_mode(&mut live).await.as_deref(), Some("default"));

    // Already in auto mode, or no auto mode offered: nothing is sent.
    for modes in [
        json!({"currentModeId": "auto", "availableModes": [{"id": "auto", "name": "Auto"}]}),
        json!({"currentModeId": "default", "availableModes": [{"id": "default", "name": "Default"}]}),
    ] {
        let fake = Fake::new();
        let want = modes["currentModeId"].as_str().unwrap().to_string();
        let cli = fake.agy_with(CliScript {
            replies: vec![
                init_rule(INIT_RESULT),
                on(
                    "session/new",
                    vec![result_of(&json!({"sessionId": ID, "modes": modes}))],
                ),
            ],
            ..CliScript::default()
        });
        let mut live = fake.start(None).await.unwrap();
        assert_eq!(ready_mode(&mut live).await, Some(want));
        assert!(
            recorded(&cli)
                .iter()
                .all(|l| l["method"] != "session/set_mode")
        );
    }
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
    let Some(SessionEvent::History { items }) = live.next_event().await else {
        panic!("no history first");
    };
    assert_eq!(
        plain_items(items),
        vec![
            Item::User {
                text: "Read the file list of this folder and reply with one short sentence."
                    .to_string(),
                sent: true,
                mid_turn: false,
                pictures: Vec::new(),
                mail: None,
                notes: Vec::new(),
            },
            Item::plain_tool(
                "Get-ChildItem -Force | Select-Object Name, Mode, Length",
                Some(true),
                Some("call_18229806172836025430".to_string())
            ),
            Item::Assistant {
                text: "The folder is empty: no files or folders.".to_string(),
                message_id: Some("m1".to_string()),
            },
        ]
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
        result_of(&in_auto(fake.json("session_new.json"))),
    ];
    let cli = fake.agy(vec![on("session/new", new_session)]);

    let mut live = fake.start(None).await.unwrap();
    assert_eq!(live.next_event().await, Some(fixture_ready()));
    wait_sent(&cli, |line| *line == refusal(json!("r1"))).await;
}

/// A `session/update` of the session `session` with `update`, as one line.
fn update_of(session: &str, update: Value) -> String {
    json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": session, "update": update}})
        .to_string()
}

/// A `session/update` of the fixtures' session.
fn update(update: Value) -> String {
    update_of(ID, update)
}

/// An agent message chunk with `text`, and `messageId` when given.
fn chunk(text: &str, message_id: Option<&str>) -> Value {
    let mut chunk =
        json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}});
    if let Some(id) = message_id {
        chunk["messageId"] = json!(id);
    }
    chunk
}

/// The response to the first prompt (whose id is 3: `initialize` 1, `session/new` 2).
fn prompt_response(result: Value) -> String {
    json!({"jsonrpc": "2.0", "id": 3, "result": result}).to_string()
}

/// A session started from the fixtures, its `Ready` read.
async fn started(fake: &Fake) -> Box<dyn LiveSession> {
    let mut live = fake.start(None).await.unwrap();
    assert_eq!(live.next_event().await, Some(fixture_ready()));
    live
}

/// The same of an agy without config options, whose `Ready` is another one.
async fn started_without_options(
    fake: &Fake,
    mut rules: Vec<(String, Vec<String>)>,
) -> (Box<dyn LiveSession>, PathBuf) {
    rules.push(without_options(fake));
    let cli = fake.agy(rules);
    let mut live = fake.start(None).await.unwrap();
    assert!(matches!(
        live.next_event().await,
        Some(SessionEvent::Ready { .. })
    ));
    (live, cli)
}

/// The events up to and with the next `TurnEnded`.
async fn turn(live: &mut Box<dyn LiveSession>) -> Vec<SessionEvent> {
    let mut events = Vec::new();
    loop {
        let event = live.next_event().await.unwrap();
        let end = matches!(event, SessionEvent::TurnEnded(_));
        events.push(event);
        if end {
            return events;
        }
    }
}

fn text(message_id: &str, delta: &str) -> SessionEvent {
    SessionEvent::Text {
        message_id: message_id.to_string(),
        delta: delta.to_string(),
    }
}

fn tool_call(id: &str, title: &str) -> SessionEvent {
    SessionEvent::plain_tool_call(id, title)
}

fn thinking(message_id: &str, delta: &str) -> SessionEvent {
    SessionEvent::Thinking {
        message_id: message_id.to_string(),
        delta: delta.to_string(),
    }
}

/// An agent thought chunk with `text`.
fn thought(text: &str) -> Value {
    json!({"sessionUpdate": "agent_thought_chunk", "content": {"type": "text", "text": text}})
}

fn usage(used: u64, size: u64) -> SessionEvent {
    SessionEvent::Usage { used, size }
}

fn tool_result(id: &str, ok: bool) -> SessionEvent {
    SessionEvent::plain_tool_result(id, ok)
}

#[tokio::test]
async fn live_unknown_requests_get_method_not_found_in_a_turn() {
    let fake = Fake::new();
    let turn_lines = vec![
        read_file_request("r2"),
        update(chunk("done", None)),
        prompt_response(json!({"stopReason": "end_turn"})),
    ];
    let cli = fake.agy(vec![on("session/prompt", turn_lines)]);
    let mut live = started(&fake).await;

    live.prompt(&Prompt::from("hi")).await.unwrap();
    assert_eq!(
        turn(&mut live).await,
        vec![
            SessionEvent::TurnStarted {},
            text("m1", "done"),
            SessionEvent::TurnEnded(TurnEnd::Done),
        ]
    );
    wait_sent(&cli, |line| *line == refusal(json!("r2"))).await;
}

#[tokio::test]
async fn live_prompt_sends_session_prompt() {
    let fake = Fake::new();
    let cli = fake.agy(vec![]);
    let mut live = started(&fake).await;

    live.prompt(&Prompt::from("hi")).await.unwrap();
    let sent = wait_sent(&cli, |line| line["method"] == "session/prompt").await;
    assert_eq!(sent["id"], json!(3));
    assert_eq!(
        sent["params"],
        json!({"sessionId": ID, "prompt": [{"type": "text", "text": "hi"}]})
    );
    assert_eq!(live.next_event().await, Some(SessionEvent::TurnStarted {}));

    live.kill();
    assert!(matches!(
        live.next_event().await,
        Some(SessionEvent::Exited { .. })
    ));
    assert_eq!(
        live.prompt(&Prompt::from("again")).await,
        Err(DriverError::Exited)
    );
}

#[tokio::test]
async fn live_updates_map_to_events() {
    let fake = Fake::new();
    let mut turn_lines = vec![update(
        json!({"sessionUpdate": "user_message_chunk", "content": {"type": "text", "text": "hi"}}),
    )];
    // What agy 1.5.27 printed for a turn that wrote a file and ran a command, but its response.
    let mut recorded_turn = fake.jsonl("turn_edit.jsonl");
    let response = recorded_turn.pop().unwrap();
    turn_lines.extend(recorded_turn);
    turn_lines.extend([
        update(chunk("A", Some("msg-7"))),
        update(chunk("B", None)),
        update(json!({"sessionUpdate": "plan", "entries": []})),
        update(chunk("C", None)),
        update(json!({"sessionUpdate": "tool_call", "toolCallId": "t9", "title": "Run x", "status": "pending"})),
        update(json!({"sessionUpdate": "tool_call_update", "toolCallId": "t9", "status": "in_progress"})),
        update(json!({"sessionUpdate": "tool_call_update", "toolCallId": "t9"})),
        update(json!({"sessionUpdate": "tool_call_update", "toolCallId": "t9", "status": "failed"})),
        update(json!({"sessionUpdate": "tool_call", "toolCallId": "t10", "status": "completed"})),
        update(json!({"sessionUpdate": "available_commands_update", "availableCommands": []})),
        update(json!({"sessionUpdate": "usage_update", "used": 1, "size": 2})),
        update(json!({"sessionUpdate": "agent_thought_chunk", "content": {"type": "text", "text": "hmm"}})),
        update(json!({"sessionUpdate": "user_message_chunk", "content": {"type": "text", "text": "again"}})),
        update_of(
            "00000000-0000-0000-0000-000000000000",
            chunk("not this session", None),
        ),
        update_of(
            "00000000-0000-0000-0000-000000000000",
            json!({"sessionUpdate": "tool_call", "toolCallId": "t11", "title": "Other"}),
        ),
        response,
    ]);
    fake.agy(vec![on("session/prompt", turn_lines)]);
    let mut live = started(&fake).await;

    live.prompt(&Prompt::from("hi")).await.unwrap();
    assert_eq!(
        plain_events(turn(&mut live).await),
        vec![
            SessionEvent::TurnStarted {},
            thinking("m1", "Thinking about the request."),
            usage(12102, 1048576),
            tool_call("call_13665328545151538398", "File perm-fixture0.txt"),
            tool_result("call_13665328545151538398", true),
            usage(12177, 1048576),
            tool_call("call_9418100075863436129", "echo hi"),
            tool_result("call_9418100075863436129", true),
            text("m2", "Created perm-fixture0.txt "),
            text("m2", "(it holds hi) "),
            text("m2", "and ran echo hi."),
            usage(12346, 1048576),
            text("msg-7", "A"),
            text("m3", "B"),
            text("m4", "C"),
            tool_call("t9", "Run x"),
            tool_result("t9", false),
            tool_call("t10", ""),
            tool_result("t10", true),
            usage(1, 2),
            thinking("m5", "hmm"),
            SessionEvent::TurnEnded(TurnEnd::Done),
        ]
    );
}

#[tokio::test]
async fn live_thoughts_map_to_thinking() {
    let fake = Fake::new();
    let turn_lines = vec![
        update(thought("a")),
        update(thought("b")),
        update(chunk("c", None)),
        update(chunk("d", None)),
        update(thought("e")),
        update(
            json!({"sessionUpdate": "tool_call", "toolCallId": "t1", "title": "Run x", "status": "pending"}),
        ),
        update(thought("f")),
        // A thought without text sends nothing.
        update(
            json!({"sessionUpdate": "agent_thought_chunk", "content": {"type": "image", "data": "AAAA", "mimeType": "image/png"}}),
        ),
        update(thought("")),
        result_of(&json!({"stopReason": "end_turn"})),
    ];
    fake.agy(vec![on("session/prompt", turn_lines)]);
    let mut live = started(&fake).await;

    live.prompt(&Prompt::from("hi")).await.unwrap();
    assert_eq!(
        plain_events(turn(&mut live).await),
        vec![
            SessionEvent::TurnStarted {},
            thinking("m1", "a"),
            thinking("m1", "b"),
            text("m2", "c"),
            text("m2", "d"),
            thinking("m3", "e"),
            tool_call("t1", "Run x"),
            thinking("m4", "f"),
            SessionEvent::TurnEnded(TurnEnd::Done),
        ]
    );
}

#[tokio::test]
async fn live_resume_goes_on_counting() {
    let fake = Fake::new();
    // The replay uses `m1` and `m2`; its thoughts make nothing and take no id.
    let mut replay: Vec<String> = [
        json!({"sessionUpdate": "user_message_chunk", "content": {"type": "text", "text": "hi"}}),
        thought("replayed"),
        chunk("one", None),
        thought("replayed again"),
        chunk("two", None),
    ]
    .into_iter()
    .map(update)
    .collect();
    replay.push(result_of(&in_auto(fake.json("session_load.json"))));
    let turn_lines = vec![
        update(thought("x")),
        update(chunk("y", None)),
        result_of(&json!({"stopReason": "end_turn"})),
    ];
    fake.agy(vec![
        on("session/load", replay),
        on("session/prompt", turn_lines),
    ]);

    let mut live = fake.start(Some(ID)).await.unwrap();
    let Some(SessionEvent::History { items }) = live.next_event().await else {
        panic!("no history first");
    };
    assert_eq!(
        items,
        vec![
            Item::User {
                text: "hi".to_string(),
                sent: true,
                mid_turn: false,
                pictures: Vec::new(),
                mail: None,
                notes: Vec::new(),
            },
            Item::Assistant {
                text: "one".to_string(),
                message_id: Some("m1".to_string()),
            },
            Item::Assistant {
                text: "two".to_string(),
                message_id: Some("m2".to_string()),
            },
        ]
    );
    assert!(matches!(
        live.next_event().await,
        Some(SessionEvent::Ready { .. })
    ));

    live.prompt(&Prompt::from("next")).await.unwrap();
    assert_eq!(
        plain_events(turn(&mut live).await),
        vec![
            SessionEvent::TurnStarted {},
            thinking("m3", "x"),
            text("m4", "y"),
            SessionEvent::TurnEnded(TurnEnd::Done),
        ]
    );
}

#[tokio::test]
async fn live_stop_reasons() {
    let cases = [
        (result_of(&json!({"stopReason": "end_turn"})), TurnEnd::Done),
        (
            result_of(&json!({"stopReason": "cancelled"})),
            TurnEnd::Interrupted,
        ),
        (
            result_of(&json!({"stopReason": "max_tokens"})),
            TurnEnd::Error {
                message: "stopped: max_tokens".to_string(),
            },
        ),
        (
            error_of("bad"),
            TurnEnd::Error {
                message: "bad".to_string(),
            },
        ),
    ];
    for (response, end) in cases {
        let fake = Fake::new();
        fake.agy(vec![on("session/prompt", vec![response])]);
        let mut live = started(&fake).await;
        live.prompt(&Prompt::from("hi")).await.unwrap();
        assert_eq!(
            turn(&mut live).await,
            vec![SessionEvent::TurnStarted {}, SessionEvent::TurnEnded(end)]
        );
    }
}

#[tokio::test]
async fn live_exit_is_the_last_event() {
    for (code, reason) in [(1, Some("exit code 1: bad".to_string())), (0, None)] {
        let fake = Fake::new();
        fake.agy_with(CliScript {
            stderr: vec!["bad".to_string()],
            replies: fake.rules(vec![on("session/prompt", fake.jsonl("turn_edit.jsonl"))]),
            exit_code: code,
            ..CliScript::default()
        });
        let mut live = started(&fake).await;
        live.prompt(&Prompt::from("hi")).await.unwrap();
        let events = turn(&mut live).await;
        assert_eq!(events.last(), Some(&SessionEvent::TurnEnded(TurnEnd::Done)));

        // agy does not answer `session/close`; it ends at the end of stdin.
        live.close().await;
        assert_eq!(
            live.next_event().await,
            Some(SessionEvent::Exited { reason })
        );
        assert_eq!(live.next_event().await, None);
        assert_eq!(live.next_event().await, None);
    }
}

#[tokio::test]
async fn live_next_event_survives_being_cancelled() {
    let fake = Fake::new();
    let pieces: Vec<String> = (0..200).map(|i| format!("d{i},")).collect();
    let mut turn_lines: Vec<String> = pieces.iter().map(|p| update(chunk(p, None))).collect();
    turn_lines.push(prompt_response(json!({"stopReason": "end_turn"})));
    fake.agy(vec![on("session/prompt", turn_lines)]);
    let mut live = started(&fake).await;
    live.prompt(&Prompt::from("go")).await.unwrap();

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
            SessionEvent::Text { delta, message_id } => {
                assert_eq!(message_id, "m1");
                delta.as_str()
            }
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(texts, pieces);
}

/// The fixture's `session/request_permission` (hand-written: agy 1.5.27 asked for none), with
/// agy's JSON-RPC id `id`, as one line.
fn permission_request(fake: &Fake, id: Value) -> String {
    let mut request = fake.json("request_permission.json");
    request["id"] = id;
    request.to_string()
}

fn option(id: &str, label: &str, role: Option<OptionRole>) -> RequestOption {
    RequestOption {
        id: id.to_string(),
        label: label.to_string(),
        role,
    }
}

/// The request the fixture's `session/request_permission` becomes.
fn fixture_request(request_id: &str) -> SessionEvent {
    SessionEvent::Request(Request {
        request_id: request_id.to_string(),
        kind: RequestKind::Permission,
        title: "echo hi".to_string(),
        body: None,
        options: vec![
            option("allow-once", "Allow", Some(OptionRole::Once)),
            option("allow-always", "Always allow", Some(OptionRole::Always)),
            option("reject-once", "Reject", None),
        ],
        questions: vec![],
    })
}

/// Closes the session, reads its events to the end and returns the lines the fake read.
async fn closed(live: &mut Box<dyn LiveSession>, cli: &Path) -> Vec<Value> {
    live.close().await;
    while live.next_event().await.is_some() {}
    recorded(cli)
}

#[tokio::test]
async fn live_permission_requests() {
    let fake = Fake::new();
    let bare = json!({
        "jsonrpc": "2.0",
        "id": 9,
        "method": "session/request_permission",
        "params": {"sessionId": ID, "toolCall": {"toolCallId": "c"}, "options": [
            {"optionId": "ok"},
            {"optionId": "no", "kind": "reject_always"},
            {"optionId": "new", "kind": "allow_forever"},
        ]},
    })
    .to_string();
    let asks = vec![
        permission_request(&fake, json!(0)),
        permission_request(&fake, json!("p2")),
        bare,
    ];
    fake.agy(vec![on("session/prompt", asks)]);
    let mut live = started(&fake).await;

    live.prompt(&Prompt::from("hi")).await.unwrap();
    assert_eq!(live.next_event().await, Some(SessionEvent::TurnStarted {}));
    assert_eq!(live.next_event().await, Some(fixture_request("q1")));
    assert_eq!(live.next_event().await, Some(fixture_request("q2")));
    assert_eq!(
        live.next_event().await,
        Some(SessionEvent::Request(Request {
            request_id: "q3".to_string(),
            kind: RequestKind::Permission,
            title: String::new(),
            body: None,
            options: vec![
                option("ok", "ok", None),
                option("no", "no", None),
                option("new", "new", None)
            ],
            questions: vec![],
        }))
    );
}

#[tokio::test]
async fn live_answers_permission_requests() {
    let fake = Fake::new();
    let cli = fake.agy(vec![on(
        "session/prompt",
        vec![permission_request(&fake, json!(0))],
    )]);
    let mut live = started(&fake).await;
    live.prompt(&Prompt::from("hi")).await.unwrap();
    assert_eq!(live.next_event().await, Some(SessionEvent::TurnStarted {}));
    assert_eq!(live.next_event().await, Some(fixture_request("q1")));

    let allow = Answer::Option {
        option_id: "allow-once".to_string(),
    };
    live.answer("q1", allow.clone()).await.unwrap();
    let answer = json!({"jsonrpc": "2.0", "id": 0, "result": {"outcome": {"outcome": "selected", "optionId": "allow-once"}}});
    wait_sent(&cli, |line| *line == answer).await;
    assert_eq!(
        live.next_event().await,
        Some(SessionEvent::RequestClosed {
            request_id: "q1".to_string(),
            outcome: RequestOutcome::Answered,
            label: Some("Allow".to_string()),
            by: None,
        })
    );

    // Answered already, or never asked: nothing is written.
    assert!(matches!(
        live.answer("q1", allow.clone()).await,
        Err(DriverError::Protocol(_))
    ));
    assert!(matches!(
        live.answer("q9", allow).await,
        Err(DriverError::Protocol(_))
    ));
    let sent = closed(&mut live, &cli).await;
    let answers: Vec<&Value> = sent.iter().filter(|l| l.get("result").is_some()).collect();
    assert_eq!(answers, vec![&answer]);
}

#[tokio::test]
async fn live_refuses_with_the_option_that_rejects() {
    let of_kinds = |kinds: &[&str]| -> Vec<Value> {
        kinds
            .iter()
            .map(|kind| json!({"optionId": format!("id-{kind}"), "name": "x", "kind": kind}))
            .collect()
    };
    let selected = |id: &str| json!({"outcome": "selected", "optionId": id});
    for (options, outcome) in [
        (
            of_kinds(&["allow_once", "reject_always", "reject_once"]),
            selected("id-reject_once"),
        ),
        (
            of_kinds(&["allow_once", "reject_always"]),
            selected("id-reject_always"),
        ),
        (
            of_kinds(&["allow_once", "allow_always"]),
            json!({"outcome": "cancelled"}),
        ),
    ] {
        let fake = Fake::new();
        let mut request = fake.json("request_permission.json");
        request["params"]["options"] = json!(options);
        let cli = fake.agy(vec![on("session/prompt", vec![request.to_string()])]);
        let mut live = started(&fake).await;
        live.prompt(&Prompt::from("hi")).await.unwrap();
        assert_eq!(live.next_event().await, Some(SessionEvent::TurnStarted {}));
        assert!(matches!(
            live.next_event().await,
            Some(SessionEvent::Request(_))
        ));

        live.refuse("q1", "Why?").await.unwrap();
        let answer = json!({"jsonrpc": "2.0", "id": 0, "result": {"outcome": outcome}});
        wait_sent(&cli, |line| *line == answer).await;
        assert_eq!(
            live.next_event().await,
            Some(SessionEvent::RequestClosed {
                request_id: "q1".to_string(),
                outcome: RequestOutcome::Answered,
                label: Some("Replied".to_string()),
                by: None,
            })
        );
        assert!(matches!(
            live.refuse("q1", "Why?").await,
            Err(DriverError::Protocol(_))
        ));
        let sent = closed(&mut live, &cli).await;
        let answers: Vec<&Value> = sent.iter().filter(|l| l.get("result").is_some()).collect();
        assert_eq!(answers, vec![&answer]);
    }
}

#[tokio::test]
async fn live_answers_take_an_offered_option() {
    let fake = Fake::new();
    let cli = fake.agy(vec![on(
        "session/prompt",
        vec![permission_request(&fake, json!(0))],
    )]);
    let mut live = started(&fake).await;
    live.prompt(&Prompt::from("hi")).await.unwrap();
    assert_eq!(live.next_event().await, Some(SessionEvent::TurnStarted {}));
    assert_eq!(live.next_event().await, Some(fixture_request("q1")));

    let answers = Answer::Answers {
        answers: [("0".to_string(), vec!["0".to_string()])].into(),
        own: Default::default(),
    };
    assert_eq!(
        live.answer("q1", answers).await,
        Err(DriverError::Protocol(
            "agy requests take one option".to_string()
        ))
    );
    let unknown = Answer::Option {
        option_id: "nope".to_string(),
    };
    assert!(matches!(
        live.answer("q1", unknown).await,
        Err(DriverError::Protocol(_))
    ));
    let sent = closed(&mut live, &cli).await;
    assert!(sent.iter().all(|l| l.get("result").is_none()), "{sent:?}");
}

#[tokio::test]
async fn live_interrupt_cancels_requests() {
    let fake = Fake::new();
    let cli = fake.agy(vec![
        on(
            "session/prompt",
            vec![permission_request(&fake, json!("p1"))],
        ),
        on("session/cancel", fake.jsonl("turn_cancelled.jsonl")),
    ]);
    let mut live = started(&fake).await;
    live.prompt(&Prompt::from("hi")).await.unwrap();
    assert_eq!(live.next_event().await, Some(SessionEvent::TurnStarted {}));
    assert_eq!(live.next_event().await, Some(fixture_request("q1")));

    let reply = live.interrupt().await.unwrap();
    assert_eq!(reply.await, Ok(Ok(())));
    assert_eq!(
        turn(&mut live).await,
        vec![
            SessionEvent::RequestClosed {
                request_id: "q1".to_string(),
                outcome: RequestOutcome::Cancelled,
                label: None,
                by: None,
            },
            text("m1", "1\n2"),
            usage(15631, 1048576),
            SessionEvent::TurnEnded(TurnEnd::Interrupted),
        ]
    );

    let sent = closed(&mut live, &cli).await;
    let after_prompt: Vec<&Value> = sent
        .iter()
        .skip_while(|l| l["method"] != "session/prompt")
        .skip(1)
        .collect();
    assert_eq!(
        after_prompt[..2],
        [
            &json!({"jsonrpc": "2.0", "id": "p1", "result": {"outcome": {"outcome": "cancelled"}}}),
            &json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": ID}}),
        ]
    );
}

/// Waits for the reply while `next_event` runs; any event meanwhile fails the test.
async fn reply_without_events<T>(
    live: &mut Box<dyn LiveSession>,
    mut reply: tokio::sync::oneshot::Receiver<T>,
) -> Result<T, tokio::sync::oneshot::error::RecvError> {
    tokio::select! {
        biased;
        result = &mut reply => result,
        event = live.next_event() => panic!("unexpected event {event:?}"),
    }
}

/// A rule answering `session/new` as an agy without config options does.
fn without_options(fake: &Fake) -> (String, Vec<String>) {
    let mut result = in_auto(fake.json("session_new.json"));
    result.as_object_mut().unwrap().remove("configOptions");
    on("session/new", vec![result_of(&result)])
}

/// The fixture's `configOptions` with `model` current, and `effort` unless the model has none.
fn options(fake: &Fake, model: &str, effort: Option<&str>) -> Value {
    let mut options = fake.json("session_new.json")["configOptions"].take();
    let list = options.as_array_mut().unwrap();
    for option in &mut *list {
        match option["category"].as_str() {
            Some("model") => option["currentValue"] = json!(model),
            Some("thought_level") => option["currentValue"] = json!(effort),
            _ => {}
        }
    }
    list.retain(|option| !option["currentValue"].is_null());
    json!({ "configOptions": options })
}

const SET_OPTION: &str = "session/set_config_option";

fn model_changed(model: &str) -> SessionEvent {
    SessionEvent::ModelChanged {
        model: model.to_string(),
    }
}

fn effort_changed(effort: &str) -> SessionEvent {
    SessionEvent::EffortChanged {
        efforts: fixture_efforts(),
        effort: Some(effort.to_string()),
    }
}

#[tokio::test]
async fn live_without_config_options() {
    let fake = Fake::new();
    let cli = fake.agy(vec![without_options(&fake)]);
    let mut live = fake.start(None).await.unwrap();
    match live.next_event().await {
        Some(SessionEvent::Ready {
            models,
            model,
            efforts,
            effort,
            ..
        }) => {
            assert_eq!(
                models,
                [
                    choice("gemini-4-neon-high", "Gemini 4 Neon (High)"),
                    choice("gemini-4-neon-xhigh", "Gemini 4 Neon (XHigh)"),
                    choice("gemini-4-neon-medium", "Gemini 4 Neon (Medium)"),
                ]
            );
            assert_eq!(model.as_deref(), Some("gemini-4-neon-high"));
            assert_eq!((efforts, effort), (vec![], None));
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        live.set_effort("low").await,
        Err(DriverError::Rejected(_))
    ));
    let sent = closed(&mut live, &cli).await;
    assert!(sent.iter().all(|l| l["method"] != SET_OPTION), "{sent:?}");
}

#[tokio::test]
async fn live_switches_follow_the_answer() {
    // What is asked for, what agy has after it, and the events.
    let cases = [
        (
            ("thought_level", "low"),
            ("gemini-4-neon", Some("low")),
            vec![effort_changed("low")],
        ),
        (
            ("model", "gemini-4-carbon"),
            ("gemini-4-carbon", Some("high")),
            vec![model_changed("gemini-4-carbon")],
        ),
        // agy picked another effort for the model by itself.
        (
            ("model", "gemini-4-carbon"),
            ("gemini-4-carbon", Some("medium")),
            vec![model_changed("gemini-4-carbon"), effort_changed("medium")],
        ),
        (
            ("model", "gemini-4-hydrogen"),
            ("gemini-4-hydrogen", None),
            vec![
                model_changed("gemini-4-hydrogen"),
                SessionEvent::EffortChanged {
                    efforts: vec![],
                    effort: None,
                },
            ],
        ),
    ];
    for ((option, value), (model, effort), changed) in cases {
        let fake = Fake::new();
        let answer = result_of(&options(&fake, model, effort));
        let cli = fake.agy(vec![on(SET_OPTION, vec![answer])]);
        let mut live = started(&fake).await;
        let mut reply = if option == "model" {
            live.set_model(value).await.unwrap()
        } else {
            live.set_effort(value).await.unwrap()
        };
        for event in changed {
            assert_eq!(live.next_event().await, Some(event), "{value}");
        }
        assert_eq!(reply.try_recv(), Ok(Ok(())));
        let sent = closed(&mut live, &cli).await;
        assert_eq!(
            request(&sent, SET_OPTION)["params"],
            json!({"sessionId": ID, "configId": option, "value": value})
        );
    }
}

#[tokio::test]
async fn live_refused_options_change_nothing() {
    let fake = Fake::new();
    let kept = result_of(&options(&fake, "gemini-4-neon", Some("high")));
    let cases = [
        (error_of("nope"), "nope"),
        // Answered, but not switched; and an answer that does not tell.
        (kept, "Antigravity CLI didn't switch to low"),
        (
            result_of(&json!({})),
            "Antigravity CLI didn't switch to low",
        ),
    ];
    for (answer, why) in cases {
        let fake = Fake::new();
        fake.agy(vec![on(SET_OPTION, vec![answer])]);
        let mut live = started(&fake).await;
        let reply = live.set_effort("low").await.unwrap();
        assert_eq!(
            reply_without_events(&mut live, reply).await,
            Ok(Err(DriverError::Rejected(why.to_string())))
        );
    }
}

#[tokio::test]
async fn live_late_option_updates_change_nothing() {
    let fake = Fake::new();
    let late = |model: &str, effort: &str| {
        let mut content = options(&fake, model, Some(effort));
        content["sessionUpdate"] = json!("config_option_update");
        update(content)
    };
    // Out of order: the newer one first.
    let updates = vec![
        result_of(&options(&fake, "gemini-4-neon", Some("low"))),
        late("gemini-4-neon", "low"),
        late("gemini-4-carbon", "high"),
        update(json!({"sessionUpdate": "session_info_update", "title": "T"})),
    ];
    fake.agy(vec![on(SET_OPTION, updates)]);
    let mut live = started(&fake).await;
    drop(live.set_effort("low").await.unwrap());
    assert_eq!(live.next_event().await, Some(effort_changed("low")));
    assert_eq!(
        live.next_event().await,
        Some(SessionEvent::Title {
            title: "T".to_string(),
            by_user: false,
        })
    );
}

#[tokio::test]
async fn live_switches_reply_through_next_event() {
    let cases = [
        ("session/set_mode", "modeId", "plan"),
        ("session/set_model", "modelId", "gemini-4-neon-xhigh"),
    ];
    for (method, key, value) in cases {
        let switch = async |live: &mut Box<dyn LiveSession>| {
            if method == "session/set_mode" {
                live.set_mode(value).await
            } else {
                live.set_model(value).await
            }
        };
        let changed = if method == "session/set_mode" {
            SessionEvent::ModeChanged {
                mode: value.to_string(),
            }
        } else {
            SessionEvent::ModelChanged {
                model: value.to_string(),
            }
        };

        // Taken.
        let fake = Fake::new();
        let rules = vec![on(method, vec![result_of(&json!({}))])];
        let (mut live, cli) = started_without_options(&fake, rules).await;
        let mut reply = switch(&mut live).await.unwrap();
        let sent = wait_sent(&cli, |line| line["method"] == method).await;
        assert_eq!(sent["params"], json!({"sessionId": ID, key: value}));
        assert_eq!(live.next_event().await, Some(changed.clone()));
        assert_eq!(reply.try_recv(), Ok(Ok(())));

        // Refused: no event.
        let fake = Fake::new();
        let rules = vec![on(method, vec![error_of("nope")])];
        let (mut live, _) = started_without_options(&fake, rules).await;
        let reply = switch(&mut live).await.unwrap();
        assert_eq!(
            reply_without_events(&mut live, reply).await,
            Ok(Err(DriverError::Rejected("nope".to_string())))
        );

        // agy ends first: the sender is dropped.
        let fake = Fake::new();
        let (mut live, _) = started_without_options(&fake, vec![]).await;
        let reply = switch(&mut live).await.unwrap();
        live.close().await;
        assert!(matches!(
            live.next_event().await,
            Some(SessionEvent::Exited { .. })
        ));
        assert!(reply.await.is_err());
    }
}

/// The sessions of `list_in_folder.json`.
fn fixture_sessions() -> Vec<ExistingSession> {
    let session = |id: &str, title: &str, updated_at| ExistingSession {
        agent_session_id: id.to_string(),
        title: title.to_string(),
        updated_at,
    };
    vec![
        session(ID, "Sixty Lines Of Numbers", Some(1_798_081_445)),
        session(
            "6e1a4d3b-9c2f-4a7b-8d8e-3f5c7b9d1a24",
            "",
            Some(1_797_995_045),
        ),
        session(
            "7f2b5e4c-0d3a-4b8c-9e9f-4a6d8c0e2b35",
            "Notes Without A Time",
            None,
        ),
    ]
}

#[tokio::test]
async fn live_lists_existing_sessions() {
    let fake = Fake::new();
    let cli = fake.agy(vec![on("session/list", fake.jsonl("list_in_folder.json"))]);
    let mut live = started(&fake).await;

    let mut reply = live.list_existing().await.unwrap().expect("a reply");
    let sent = wait_sent(&cli, |line| line["method"] == "session/list").await;
    assert_eq!(sent["params"], json!({"cwd": fake.cwd()}));
    assert!(reply.try_recv().is_err(), "replied before next_event");
    assert_eq!(
        reply_without_events(&mut live, reply).await,
        Ok(Ok(fixture_sessions()))
    );
}

#[tokio::test]
async fn live_list_keeps_only_this_folder() {
    let fake = Fake::new();
    let entry = |id: &str, cwd: String| json!({"sessionId": id, "cwd": cwd, "title": "x", "updatedAt": "0001-01-01T00:00:00Z"});
    let mut sessions = vec![
        entry("here", fake.cwd()),
        entry("other", fake.home.to_string_lossy().into_owned()),
        entry("sub", fake.work.join("sub").to_string_lossy().into_owned()),
    ];
    let mut kept = vec!["here"];
    if cfg!(windows) {
        sessions.push(entry("slash", slash_drive(&fake.work)));
        kept.push("slash");
    }
    fake.agy(vec![on(
        "session/list",
        vec![result_of(&json!({ "sessions": sessions }))],
    )]);
    let mut live = started(&fake).await;

    let reply = live.list_existing().await.unwrap().expect("a reply");
    let listed = reply_without_events(&mut live, reply)
        .await
        .unwrap()
        .unwrap();
    let ids: Vec<&str> = listed.iter().map(|s| s.agent_session_id.as_str()).collect();
    assert_eq!(ids, kept);
    assert!(listed.iter().all(|s| s.updated_at.is_none()), "{listed:?}");
}

#[tokio::test]
async fn live_lists_during_a_turn() {
    let fake = Fake::new();
    fake.agy(vec![on(
        "session/prompt",
        fake.jsonl("turn_with_list.jsonl"),
    )]);
    let mut live = started(&fake).await;

    // The recording holds the answer to the listing (id 4), so it is asked before any event is
    // read.
    live.prompt(&Prompt::from("hi")).await.unwrap();
    let mut reply = live.list_existing().await.unwrap().expect("a reply");
    assert_eq!(
        turn(&mut live).await,
        vec![
            SessionEvent::TurnStarted {},
            usage(0, 1048576),
            SessionEvent::Title {
                title: "Sixty Lines Of Numbers".to_string(),
                by_user: false,
            },
            text("step-1", "1\n2\n3\n4\n5\n"),
            text("step-1", "6\n7\n8\n9\n10\n11\n12\n13\n14\n1"),
            text("step-1", "5\n16\n17\n18\n19\n20\n21\n22\n2"),
            text("step-1", "3\n24\n25\n26\n27\n28\n29\n30\n31\n32\n33"),
            text("step-1", "\n34\n35\n36\n37\n38\n39\n40\n41"),
            text("step-1", "\n42\n43\n44\n45\n46\n47\n48\n49\n50\n51\n"),
            text("step-1", "52\n53\n54\n55\n56\n57\n58\n59\n60"),
            usage(14215, 1048576),
            SessionEvent::TurnEnded(TurnEnd::Done),
        ]
    );
    assert_eq!(reply.try_recv(), Ok(Ok(fixture_sessions())));
}

#[tokio::test]
async fn live_list_errors() {
    for (answer, why) in [
        (error_of("no list"), "no list"),
        (
            result_of(&json!({})),
            "session/list result has no sessions list",
        ),
    ] {
        let fake = Fake::new();
        fake.agy(vec![on("session/list", vec![answer])]);
        let mut live = started(&fake).await;
        let reply = live.list_existing().await.unwrap().expect("a reply");
        assert_eq!(
            reply_without_events(&mut live, reply).await,
            Ok(Err(DriverError::Protocol(why.to_string())))
        );
    }
}

#[tokio::test]
async fn live_list_ends_with_the_process() {
    let fake = Fake::new();
    fake.agy(vec![]);
    let mut live = started(&fake).await;
    let reply = live.list_existing().await.unwrap().expect("a reply");
    live.close().await;
    assert!(matches!(
        live.next_event().await,
        Some(SessionEvent::Exited { .. })
    ));
    assert!(reply.await.is_err());
}

#[tokio::test]
async fn live_rename_is_not_supported() {
    let fake = Fake::new();
    let cli = fake.agy(vec![on(
        "session/prompt",
        vec![result_of(&json!({"stopReason": "end_turn"}))],
    )]);
    let mut live = started(&fake).await;
    let sent_before = recorded(&cli).len();

    assert!(matches!(live.rename("New name").await, Ok(None)));
    live.prompt(&Prompt::from("hi")).await.unwrap();
    let events = turn(&mut live).await;
    assert_eq!(events.first(), Some(&SessionEvent::TurnStarted {}));
    assert_eq!(events.last(), Some(&SessionEvent::TurnEnded(TurnEnd::Done)));

    let sent = closed(&mut live, &cli).await;
    let after: Vec<&str> = sent[sent_before..]
        .iter()
        .filter_map(|l| l["method"].as_str())
        .collect();
    assert_eq!(after, ["session/prompt", "session/close"], "{sent:#?}");
}

#[tokio::test]
async fn live_set_model_without_models() {
    let fake = Fake::new();
    let cli = fake.agy_with(CliScript {
        replies: vec![
            init_rule(INIT_RESULT),
            on("session/new", vec![result_of(&json!({"sessionId": ID}))]),
        ],
        ..CliScript::default()
    });
    let mut live = fake.start(None).await.unwrap();
    assert!(matches!(
        live.next_event().await,
        Some(SessionEvent::Ready { .. })
    ));

    assert_eq!(
        live.set_model("x").await.err(),
        Some(DriverError::Rejected(
            "Antigravity CLI doesn't support switching models".to_string()
        ))
    );
    let sent = closed(&mut live, &cli).await;
    assert!(
        sent.iter().all(|l| l["method"] != "session/set_model"),
        "{sent:?}"
    );
}

#[tokio::test]
async fn live_agent_mode_and_title_updates() {
    let fake = Fake::new();
    // What agy 1.5.27 printed for a first turn (its title among it), but its response.
    let mut turn_lines = fake.jsonl("turn_list.jsonl");
    let response = turn_lines.pop().unwrap();
    let mode =
        |id: &str| update(json!({"sessionUpdate": "current_mode_update", "currentModeId": id}));
    let title = |t: &str| update(json!({"sessionUpdate": "session_info_update", "title": t}));
    turn_lines.extend([
        mode("auto"),
        mode("plan"),
        mode("plan"),
        title("Read Folder File List"),
        title("T"),
        title("T"),
        title(""),
        update(json!({"sessionUpdate": "session_info_update"})),
        response,
    ]);
    fake.agy(vec![on("session/prompt", turn_lines)]);
    let mut live = started(&fake).await;

    live.prompt(&Prompt::from("hi")).await.unwrap();
    let tool = "call_18229806172836025430";
    assert_eq!(
        plain_events(turn(&mut live).await),
        vec![
            SessionEvent::TurnStarted {},
            usage(0, 1048576),
            SessionEvent::Title {
                title: "Read Folder File List".to_string(),
                by_user: false,
            },
            usage(11727, 1048576),
            tool_call(
                tool,
                "Get-ChildItem -Force | Select-Object Name, Mode, Length"
            ),
            tool_result(tool, true),
            text("m1", "The folder is empty: "),
            text("m1", "no files or folders."),
            usage(11794, 1048576),
            SessionEvent::ModeChanged {
                mode: "plan".to_string()
            },
            SessionEvent::Title {
                title: "T".to_string(),
                by_user: false,
            },
            SessionEvent::TurnEnded(TurnEnd::Done),
        ]
    );
}

#[tokio::test]
async fn live_close_and_kill() {
    let fake = Fake::new();
    let cli = fake.agy(vec![]);
    let mut live = started(&fake).await;
    live.close().await;
    assert_eq!(
        live.next_event().await,
        Some(SessionEvent::Exited { reason: None })
    );
    assert_eq!(live.next_event().await, None);
    let sent = recorded(&cli);
    let last = sent.last().unwrap();
    assert_eq!(last["method"], "session/close");
    assert_eq!(last["params"], json!({"sessionId": ID}));

    let fake = Fake::new();
    fake.agy(vec![]);
    let mut live = started(&fake).await;
    live.kill();
    assert!(matches!(
        live.next_event().await,
        Some(SessionEvent::Exited { .. })
    ));
    assert_eq!(live.next_event().await, None);
}

/// `events` with every tool event's details left out (a tool result keeps only `ok`), for the
/// tests of what events the updates make; the details have tests of their own.
fn plain_events(events: Vec<SessionEvent>) -> Vec<SessionEvent> {
    events
        .into_iter()
        .map(|event| match event {
            SessionEvent::ToolCall {
                tool_call_id,
                title,
                ..
            } => SessionEvent::plain_tool_call(tool_call_id, title),
            SessionEvent::ToolResult {
                tool_call_id, ok, ..
            } => SessionEvent::plain_tool_result(tool_call_id, ok),
            other => other,
        })
        .collect()
}

/// The tool events of a recorded turn (`fixture` without its response, then a response),
/// played in a live session.
async fn tool_events_of(fake: &Fake, fixture: &str) -> Vec<SessionEvent> {
    fake.agy(vec![on("session/prompt", fake.jsonl(fixture))]);
    let mut live = started(fake).await;
    live.prompt(&Prompt::from("hi")).await.unwrap();
    turn(&mut live)
        .await
        .into_iter()
        .filter(|e| {
            matches!(
                e,
                SessionEvent::ToolCall { .. } | SessionEvent::ToolResult { .. }
            )
        })
        .collect()
}

#[tokio::test]
async fn live_tool_details() {
    // What agy 1.5.27 printed for a command.
    let fake = Fake::new();
    let raw: Value = serde_json::from_str(&fake.jsonl("turn_list.jsonl")[4]).unwrap();
    let raw_input = &raw["params"]["update"]["rawInput"];
    let command = "Get-ChildItem -Force | Select-Object Name, Mode, Length";
    let id = "call_18229806172836025430";
    assert_eq!(
        tool_events_of(&fake, "turn_list.jsonl").await,
        [
            SessionEvent::ToolCall {
                tool_call_id: id.into(),
                title: command.into(),
                kind: Some(ToolKind::Execute),
                target: Some(command.into()),
                input: Some(serde_json::to_string_pretty(raw_input).unwrap()),
                diff: None,
                todos: None,
                picture: None,
                truncated: false,
            },
            SessionEvent::ToolResult {
                tool_call_id: id.into(),
                ok: true,
                output: Some("Command exited with code 0.\n\nNo output from the command.".into()),
                diff: None,
                title: Some(command.into()),
                kind: Some(ToolKind::Execute),
                target: Some(command.into()),
                todos: None,
                picture: None,
                truncated: false,
            },
        ]
    );

    // A new file: the diff (no text before) comes with the final update; the path in the
    // target is relative, the diff's is as agy gives it.
    let fake = Fake::new();
    let raw: Value = serde_json::from_str(&fake.jsonl("turn_edit.jsonl")[2]).unwrap();
    let raw_input = &raw["params"]["update"]["rawInput"];
    let id = "call_13665328545151538398";
    let events = tool_events_of(&fake, "turn_edit.jsonl").await;
    assert_eq!(
        events[..2],
        [
            SessionEvent::ToolCall {
                tool_call_id: id.into(),
                title: "File perm-fixture0.txt".into(),
                kind: Some(ToolKind::Edit),
                target: Some("perm-fixture0.txt".into()),
                input: Some(serde_json::to_string_pretty(raw_input).unwrap()),
                diff: None,
                todos: None,
                picture: None,
                truncated: false,
            },
            SessionEvent::ToolResult {
                tool_call_id: id.into(),
                ok: true,
                output: None,
                diff: Some(ToolDiff {
                    path: format!("{}/perm-fixture0.txt", fake.cwd()),
                    old_text: None,
                    new_text: "hi".into(),
                }),
                title: Some(format!("File {}/perm-fixture0.txt", fake.cwd())),
                kind: Some(ToolKind::Edit),
                target: Some("perm-fixture0.txt".into()),
                todos: None,
                picture: None,
                truncated: false,
            },
        ]
    );
}

#[tokio::test]
async fn live_edit_existing_has_old_text() {
    // Handwritten from `turn_edit.jsonl` (no real sample): a change to a file that was there.
    let fake = Fake::new();
    let events = tool_events_of(&fake, "turn_edit_existing.jsonl").await;
    let SessionEvent::ToolResult {
        diff: Some(diff),
        target,
        ok: true,
        ..
    } = &events[1]
    else {
        panic!("{events:?}");
    };
    assert_eq!(
        diff,
        &ToolDiff {
            path: format!("{}/notes.txt", fake.cwd()),
            old_text: Some("first\nold line\n".into()),
            new_text: "first\nnew line\n".into(),
        }
    );
    assert_eq!(target.as_deref(), Some("notes.txt"));
}

fn updates() -> Updates {
    Updates::new(Path::new("/w/proj"))
}

#[test]
fn updates_hold_until_final() {
    let mut u = updates();
    let call = json!({"sessionUpdate": "tool_call", "toolCallId": "c1", "status": "in_progress",
        "title": "A", "kind": "read", "locations": [{"path": "/w/proj/a.txt"}]});
    assert_eq!(
        u.events(&call),
        [SessionEvent::ToolCall {
            tool_call_id: "c1".into(),
            title: "A".into(),
            kind: Some(ToolKind::Read),
            target: Some("a.txt".into()),
            input: None,
            diff: None,
            todos: None,
            picture: None,
            truncated: false,
        }]
    );
    let moved = json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1",
        "status": "in_progress", "title": "B", "kind": "edit",
        "locations": [{"path": "/w/proj/b.txt"}],
        "content": [{"type": "content", "content": {"type": "text", "text": "half"}}]});
    assert_eq!(u.events(&moved), []);
    let done = json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed",
        "content": [{"type": "content", "content": {"type": "text", "text": "one"}},
                    {"type": "content", "content": {"type": "text", "text": "two"}}]});
    assert_eq!(
        u.events(&done),
        [SessionEvent::ToolResult {
            tool_call_id: "c1".into(),
            ok: true,
            output: Some("one\ntwo".into()),
            diff: None,
            title: Some("B".into()),
            kind: Some(ToolKind::Edit),
            target: Some("b.txt".into()),
            todos: None,
            picture: None,
            truncated: false,
        }]
    );

    // No update before the end: the result still carries the call's title, kind and target.
    let call = json!({"sessionUpdate": "tool_call", "toolCallId": "c2", "status": "pending",
        "title": "Run ls", "kind": "execute", "rawInput": {"command": "ls"}});
    assert_eq!(u.events(&call).len(), 1);
    let failed = json!({"sessionUpdate": "tool_call_update", "toolCallId": "c2", "status": "failed",
        "rawOutput": {"output": "denied"}});
    assert_eq!(
        u.events(&failed),
        [SessionEvent::ToolResult {
            tool_call_id: "c2".into(),
            ok: false,
            output: Some("denied".into()),
            diff: None,
            title: Some("Run ls".into()),
            kind: Some(ToolKind::Execute),
            target: Some("ls".into()),
            todos: None,
            picture: None,
            truncated: false,
        }]
    );
    // The call is forgotten once it ended: a late update makes nothing of it.
    assert_eq!(
        u.events(&json!({"sessionUpdate": "tool_call_update", "toolCallId": "c2", "status": "in_progress"})),
        []
    );

    // A kind not in the set, and no kind at all, are `other`.
    for (id, call) in [
        (
            "c3",
            json!({"sessionUpdate": "tool_call", "toolCallId": "c3", "title": "X", "kind": "unknown_x"}),
        ),
        (
            "c4",
            json!({"sessionUpdate": "tool_call", "toolCallId": "c4", "title": "X"}),
        ),
    ] {
        let events = u.events(&call);
        assert!(
            matches!(&events[..], [SessionEvent::ToolCall { tool_call_id, kind: Some(ToolKind::Other), .. }] if tool_call_id == id),
            "{events:?}"
        );
    }

    // A diff that comes with the call is not sent again with the result.
    let call = json!({"sessionUpdate": "tool_call", "toolCallId": "c5", "kind": "edit", "title": "E",
        "rawInput": {"path": "x"},
        "content": [{"type": "diff", "path": "/w/proj/x", "oldText": "a", "newText": "b"}]});
    let events = u.events(&call);
    assert!(
        matches!(
            &events[..],
            [SessionEvent::ToolCall {
                diff: Some(_),
                input: None,
                ..
            }]
        ),
        "{events:?}"
    );
    let events = u.events(
        &json!({"sessionUpdate": "tool_call_update", "toolCallId": "c5", "status": "completed"}),
    );
    assert!(
        matches!(&events[..], [SessionEvent::ToolResult { diff: None, .. }]),
        "{events:?}"
    );
}

fn target_of(call: Value) -> Option<String> {
    match &updates().events(&call)[..] {
        [SessionEvent::ToolCall { target, .. }] => target.clone(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn agy_target_order() {
    let base = json!({"sessionUpdate": "tool_call", "toolCallId": "c", "title": "The title"});
    let with = |extra: Value| {
        let mut call = base.clone();
        call.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        call
    };
    let input = json!({"CommandLine": "a", "command": "b", "Path": "c", "path": "d"});
    // Locations first; under the working folder (either separator) it is relative.
    assert_eq!(
        target_of(with(
            json!({"locations": [{"path": "/w/proj\\src/m.rs"}], "rawInput": input})
        )),
        Some("src/m.rs".into())
    );
    assert_eq!(
        target_of(with(
            json!({"locations": [{"path": "\\w\\proj\\src\\m.rs"}]})
        )),
        Some("src/m.rs".into())
    );
    // Not under it (a folder whose name only starts the same, another folder): as it is.
    assert_eq!(
        target_of(with(json!({"locations": [{"path": "/w/project/m.rs"}]}))),
        Some("/w/project/m.rs".into())
    );
    assert_eq!(
        target_of(with(json!({"locations": [{"path": "/other/m.rs"}]}))),
        Some("/other/m.rs".into())
    );
    // Then rawInput's CommandLine, command, Path, path; then the title.
    assert_eq!(
        target_of(with(json!({"rawInput": input}))),
        Some("a".into())
    );
    assert_eq!(
        target_of(with(
            json!({"rawInput": {"command": "b", "Path": "c", "path": "d"}})
        )),
        Some("b".into())
    );
    assert_eq!(
        target_of(with(json!({"rawInput": {"Path": "c", "path": "d"}}))),
        Some("c".into())
    );
    assert_eq!(
        target_of(with(json!({"rawInput": {"path": "d"}}))),
        Some("d".into())
    );
    assert_eq!(
        target_of(with(json!({"rawInput": {"other": "e"}}))),
        Some("The title".into())
    );
    assert_eq!(target_of(base.clone()), Some("The title".into()));
    // The first line, at most 200 characters.
    assert_eq!(
        target_of(with(
            json!({"rawInput": {"command": format!("{}\nmore", "x".repeat(300))}})
        )),
        Some("x".repeat(200))
    );

    // A Windows working folder, the drive in another case.
    assert_eq!(
        relative_to("c:/Users/u/proj/a.txt", "C:\\Users\\u\\proj"),
        Some("a.txt".into())
    );
    assert_eq!(
        relative_to("C:\\Users\\u\\proj", "C:\\Users\\u\\proj"),
        None
    );
}

#[tokio::test]
async fn live_usage_updates() {
    let fake = Fake::new();
    let report = |used: Value, size: Value| {
        update(json!({"sessionUpdate": "usage_update", "used": used, "size": size}))
    };
    let size = || json!(1048576);
    let mut lines = vec![
        update(chunk("a", None)),
        report(json!(12102), size()),
        // The update ends the text before it: the next chunk gets a new id.
        update(chunk("b", None)),
        report(json!(0), size()),
        update(json!({"sessionUpdate": "usage_update", "size": 1048576})),
        update(json!({"sessionUpdate": "usage_update", "used": 1})),
        report(json!(5), json!(0)),
    ];
    for bad in [json!(-1), json!(1.5), json!("1"), Value::Null] {
        lines.push(report(bad.clone(), size()));
        lines.push(report(json!(5), bad));
    }
    lines.push(prompt_response(json!({"stopReason": "end_turn"})));
    fake.agy(vec![on("session/prompt", lines)]);
    let mut live = started(&fake).await;

    live.prompt(&Prompt::from("hi")).await.unwrap();
    assert_eq!(
        turn(&mut live).await,
        vec![
            SessionEvent::TurnStarted {},
            text("m1", "a"),
            usage(12102, 1048576),
            text("m2", "b"),
            usage(0, 1048576),
            SessionEvent::TurnEnded(TurnEnd::Done),
        ]
    );

    // In a replay it makes no item, and no event after the history.
    let fake = Fake::new();
    let mut replay = fake.jsonl("load_replay.jsonl");
    replay.insert(1, report(json!(12102), size()));
    replay.push(report(json!(11794), size()));
    replay.push(result_of(&in_auto(fake.json("session_load.json"))));
    fake.agy(vec![on("session/load", replay)]);
    let mut live = fake.start(Some(ID)).await.unwrap();
    let Some(SessionEvent::History { items }) = live.next_event().await else {
        panic!("no history first");
    };
    assert_eq!(items.len(), 3, "{items:?}");
    assert_eq!(live.next_event().await, Some(fixture_ready()));
    live.close().await;
    assert_eq!(
        live.next_event().await,
        Some(SessionEvent::Exited { reason: None })
    );
}

#[tokio::test]
async fn live_update_steps_become_todos() {
    // What agy 1.5.27 printed when asked to make three files one by one (`turn_steps.jsonl`):
    // an `update_steps` before each file and one after the last.
    use hub_agent_base::session::{TodoEntry, TodoOp, TodoStatus, ToolTodos};
    let fake = Fake::new();
    let events = tool_events_of(&fake, "turn_steps.jsonl").await;

    let list = |statuses: [TodoStatus; 3]| ToolTodos {
        op: TodoOp::Replace,
        items: ["a", "b", "c"]
            .iter()
            .zip(statuses)
            .map(|(name, status)| TodoEntry {
                id: None,
                text: Some(format!("建立 {name}.txt")),
                status: Some(status),
            })
            .collect(),
    };
    use TodoStatus::{Completed as C, InProgress as I, Pending as P};
    let lists = [
        list([I, P, P]),
        list([C, I, P]),
        list([C, C, I]),
        list([C, C, C]),
    ];
    let files = ["a.txt", "b.txt", "c.txt"];

    assert_eq!(events.len(), 2 * (lists.len() + files.len()), "{events:#?}");
    for (n, pair) in events.chunks(2).enumerate() {
        let (call_id, call_kind, call_target, call_todos) = match &pair[0] {
            SessionEvent::ToolCall {
                tool_call_id,
                kind,
                target,
                todos,
                ..
            } => (tool_call_id, kind, target, todos),
            other => panic!("not a call: {other:?}"),
        };
        let (result_id, ok, result_kind, result_target, result_todos) = match &pair[1] {
            SessionEvent::ToolResult {
                tool_call_id,
                ok,
                kind,
                target,
                todos,
                ..
            } => (tool_call_id, ok, kind, target, todos),
            other => panic!("not a result: {other:?}"),
        };
        assert_eq!(call_id, result_id);
        assert!(ok, "{pair:?}");
        assert_eq!(result_todos, &None);
        // Steps, then a file, then steps, …; the last steps after the last file.
        if n % 2 == 0 {
            assert_eq!(call_kind, &Some(ToolKind::Todos), "{pair:?}");
            assert_eq!(call_todos.as_ref(), Some(&lists[n / 2]));
            assert_eq!(result_kind, &Some(ToolKind::Todos), "{pair:?}");
        } else {
            let file = Some(files[n / 2].to_string());
            assert_eq!(call_kind, &Some(ToolKind::Edit), "{pair:?}");
            assert_eq!(call_target, &file);
            assert_eq!(call_todos, &None);
            assert_eq!(result_kind, &Some(ToolKind::Edit), "{pair:?}");
            assert_eq!(result_target, &file);
        }
    }
}

/// Asserts no event comes within a second.
async fn no_event(live: &mut Box<dyn LiveSession>) {
    let got = tokio::time::timeout(Duration::from_secs(1), live.next_event()).await;
    assert!(got.is_err(), "{got:?}");
}

/// The events up to and with the `n`th `Usage`.
async fn until_usages(live: &mut Box<dyn LiveSession>, n: usize) -> Vec<SessionEvent> {
    let mut events = Vec::new();
    let mut seen = 0;
    while seen < n {
        let event = live.next_event().await.unwrap();
        if matches!(event, SessionEvent::Usage { .. }) {
            seen += 1;
        }
        events.push(event);
    }
    events
}

/// Now, in Unix milliseconds.
fn now_ms() -> i64 {
    i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap()
}

/// The turn markers of `events`, in order: `start`, `end <how>`, `reply`, `text <delta>` and
/// `bg [<id> <kind>, ...]`. Asserts each background item's `startedAt` is within
/// `from..=to`, and returns the descriptions of the items, by id.
fn marks(events: &[SessionEvent], from: i64, to: i64) -> (Vec<String>, Vec<(String, String)>) {
    let mut marks = Vec::new();
    let mut descriptions = Vec::new();
    for event in events {
        match event {
            SessionEvent::TurnStarted {} => marks.push("start".to_string()),
            SessionEvent::TurnEnded(end) => marks.push(format!("end {end:?}")),
            SessionEvent::ReplyArrived {} => marks.push("reply".to_string()),
            SessionEvent::Text { delta, .. } => marks.push(format!("text {delta}")),
            SessionEvent::Background { items } => {
                let list: Vec<String> = items
                    .iter()
                    .map(|item| {
                        let at = item.started_at.expect("startedAt");
                        assert!(from <= at && at <= to, "{item:?} not in {from}..={to}");
                        descriptions.push((item.id.clone(), item.description.clone()));
                        let kind = serde_json::to_value(item.kind).unwrap();
                        format!("{} {}", item.id, kind.as_str().unwrap())
                    })
                    .collect();
                marks.push(format!("bg [{}]", list.join(", ")));
            }
            _ => {}
        }
    }
    (marks, descriptions)
}

/// Only the `bg` markers of `marks`.
fn bg_marks(marks: &[String]) -> Vec<&str> {
    marks
        .iter()
        .filter(|m| m.starts_with("bg "))
        .map(String::as_str)
        .collect()
}

#[tokio::test]
async fn live_daemon_command_is_background() {
    // What agy 1.5.27 printed for a daemon command (`agy5.jsonl`): the turn ends while the
    // command runs; it completes later and agy replies by itself.
    let fake = Fake::new();
    fake.agy(vec![on("session/prompt", fake.jsonl("turn_daemon.jsonl"))]);
    let mut live = started(&fake).await;
    let from = now_ms();

    live.prompt(&Prompt::from("run a daemon")).await.unwrap();
    let mut events = turn(&mut live).await;
    events.extend(until_usages(&mut live, 1).await);
    let (marks, descriptions) = marks(&events, from, now_ms());
    let daemon = "call_13660987548533993760";
    let ended = marks.iter().position(|m| m == "end Done").unwrap();
    let bg: Vec<(usize, &String)> = marks
        .iter()
        .enumerate()
        .filter(|(_, m)| m.starts_with("bg "))
        .collect();
    assert_eq!(
        bg.iter().map(|(_, m)| m.as_str()).collect::<Vec<_>>(),
        vec![format!("bg [{daemon} shell]").as_str(), "bg []"],
        "{marks:?}"
    );
    assert!(bg[0].0 < ended && ended < bg[1].0, "{marks:?}");
    assert_eq!(
        descriptions,
        vec![(daemon.to_string(), "sleep 30; echo agy-done".to_string())]
    );
}

#[tokio::test]
async fn live_schedule_is_background_until_deleted() {
    // What agy 1.5.27 printed for a recurring schedule, its two ticks, and its deletion
    // (`agy3.jsonl`).
    let fake = Fake::new();
    fake.agy(vec![
        (
            "delete it".to_string(),
            fake.jsonl("turn_schedule_delete.jsonl"),
        ),
        on("session/prompt", fake.jsonl("turn_schedule.jsonl")),
    ]);
    let mut live = started(&fake).await;
    let from = now_ms();
    let schedule = "call_16896827671335451197";

    live.prompt(&Prompt::from("make a schedule")).await.unwrap();
    let first = turn(&mut live).await;
    let (first_marks, descriptions) = marks(&first, from, now_ms());
    assert_eq!(
        bg_marks(&first_marks),
        vec![format!("bg [{schedule} scheduled]").as_str()],
        "{first_marks:?}"
    );
    assert_eq!(
        descriptions,
        vec![(schedule.to_string(), "reply with the word tick".to_string())]
    );
    // The two ticks, up to the recording's last `usage_update`.
    let ticks = until_usages(&mut live, 2).await;
    assert_eq!(
        bg_marks(&marks(&ticks, from, now_ms()).0),
        Vec::<&str>::new()
    );

    live.prompt(&Prompt::from("delete it")).await.unwrap();
    let second = turn(&mut live).await;
    let (second_marks, _) = marks(&second, from, now_ms());
    assert_eq!(bg_marks(&second_marks), vec!["bg []"], "{second_marks:?}");
    no_event(&mut live).await;
}

#[tokio::test]
async fn live_timer_counts_within_the_turn() {
    // What agy 1.5.27 printed for a one-shot timer (`agy2.jsonl`): agy holds the turn until
    // it goes off.
    let fake = Fake::new();
    fake.agy(vec![on("session/prompt", fake.jsonl("turn_timer.jsonl"))]);
    let mut live = started(&fake).await;
    let from = now_ms();

    live.prompt(&Prompt::from("set a timer")).await.unwrap();
    let events = turn(&mut live).await;
    let (marks, descriptions) = marks(&events, from, now_ms());
    let timer = "call_15010989711241521466";
    assert_eq!(
        bg_marks(&marks),
        vec![format!("bg [{timer} scheduled]").as_str(), "bg []"],
        "{marks:?}"
    );
    assert_eq!(marks.last().map(String::as_str), Some("end Done"));
    assert_eq!(
        descriptions,
        vec![(timer.to_string(), "reply with the word woke".to_string())]
    );
}

#[tokio::test]
async fn live_timer_leaves_on_stop() {
    // What agy 1.5.27 printed when stopped during a one-shot timer (`agy7.jsonl`).
    let fake = Fake::new();
    fake.agy(vec![
        on("session/cancel", fake.jsonl("turn_timer_cancelled.jsonl")),
        on("session/prompt", fake.jsonl("turn_timer_stop.jsonl")),
    ]);
    let mut live = started(&fake).await;
    let from = now_ms();
    let timer = "call_4099927676238253630";

    live.prompt(&Prompt::from("set a timer")).await.unwrap();
    let mut before = Vec::new();
    loop {
        let event = live.next_event().await.unwrap();
        let listed = matches!(&event, SessionEvent::Background { items } if !items.is_empty());
        before.push(event);
        if listed {
            break;
        }
    }
    let (before_marks, _) = marks(&before, from, now_ms());
    assert_eq!(
        bg_marks(&before_marks),
        vec![format!("bg [{timer} scheduled]").as_str()]
    );

    live.interrupt().await.unwrap().await.unwrap().unwrap();
    let after = turn(&mut live).await;
    let (after_marks, _) = marks(&after, from, now_ms());
    let after_marks: Vec<&str> = after_marks
        .iter()
        .map(String::as_str)
        .filter(|m| m.starts_with("bg ") || m.starts_with("end "))
        .collect();
    assert_eq!(after_marks, vec!["bg []", "end Interrupted"]);
}

#[tokio::test]
async fn live_plain_commands_and_subagents_are_not_background() {
    // What agy 1.5.27 printed for a background command and a subagent (`agy1.jsonl`), and for
    // a command it was told not to wait for (`agy9.jsonl`): agy holds the turn for both.
    for fixture in [
        "turn_background_command.jsonl",
        "turn_background_no_wait.jsonl",
    ] {
        let fake = Fake::new();
        fake.agy(vec![on("session/prompt", fake.jsonl(fixture))]);
        let mut live = started(&fake).await;
        live.prompt(&Prompt::from("run it")).await.unwrap();
        let events = turn(&mut live).await;
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, SessionEvent::Background { .. })),
            "{fixture}: {events:#?}"
        );
    }
}

#[tokio::test]
async fn live_replayed_calls_are_not_background() {
    // A resumed session replays a schedule still in progress: the old process's, ended with it.
    let fake = Fake::new();
    let replayed = update(json!({
        "sessionUpdate": "tool_call",
        "toolCallId": "call_old",
        "name": "schedule",
        "rawInput": {"CronExpression": "* * * * *", "Prompt": "tick"},
        "status": "in_progress",
    }));
    fake.agy(vec![
        on(
            "session/load",
            vec![
                replayed,
                result_of(&in_auto(fake.json("session_load.json"))),
            ],
        ),
        on("session/prompt", fake.jsonl("turn_list.jsonl")),
    ]);
    let mut live = fake.start(Some(ID)).await.unwrap();
    assert!(matches!(
        live.next_event().await,
        Some(SessionEvent::History { .. })
    ));
    assert_eq!(live.next_event().await, Some(fixture_ready()));
    no_event(&mut live).await;

    live.prompt(&Prompt::from("hi")).await.unwrap();
    let events = turn(&mut live).await;
    assert_eq!(events.first(), Some(&SessionEvent::TurnStarted {}));
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, SessionEvent::Background { .. })),
        "{events:#?}"
    );
}

/// The next event, which must come within 5 seconds.
async fn next_soon(live: &mut Box<dyn LiveSession>) -> SessionEvent {
    tokio::time::timeout(Duration::from_secs(5), live.next_event())
        .await
        .expect("no event")
        .unwrap()
}

/// Only the `start`, `end`, `reply` and `text` markers of `events`.
fn reply_marks(events: &[SessionEvent]) -> Vec<String> {
    marks(events, i64::MIN, i64::MAX)
        .0
        .into_iter()
        .filter(|m| !m.starts_with("bg "))
        .collect()
}

#[tokio::test]
async fn live_reply_after_a_daemon_command() {
    let fake = Fake::new();
    fake.agy(vec![on("session/prompt", fake.jsonl("turn_daemon.jsonl"))]);
    let mut live = started(&fake).await;

    live.prompt(&Prompt::from("run a daemon")).await.unwrap();
    let mut events = turn(&mut live).await;
    events.extend(until_usages(&mut live, 1).await);
    events.push(next_soon(&mut live).await);
    let marks = reply_marks(&events);
    assert_eq!(
        marks[marks.len() - 3..],
        [
            "end Done".to_string(),
            "text \n\n已完成，輸出為 agy-done。".to_string(),
            "reply".to_string(),
        ][..],
        "{marks:?}"
    );
    assert_eq!(marks.iter().filter(|m| *m == "start").count(), 1);
    assert_eq!(marks.iter().filter(|m| *m == "reply").count(), 1);
    // After the `Usage` of agy's last update.
    assert_eq!(events.last(), Some(&SessionEvent::ReplyArrived {}));
    assert!(matches!(
        events[events.len() - 2],
        SessionEvent::Usage { .. }
    ));
    no_event(&mut live).await;
}

#[tokio::test]
async fn live_reply_on_each_scheduled_tick() {
    let fake = Fake::new();
    fake.agy(vec![
        (
            "delete it".to_string(),
            fake.jsonl("turn_schedule_delete.jsonl"),
        ),
        on("session/prompt", fake.jsonl("turn_schedule.jsonl")),
    ]);
    let mut live = started(&fake).await;

    live.prompt(&Prompt::from("make a schedule")).await.unwrap();
    let first = turn(&mut live).await;
    assert!(!reply_marks(&first).contains(&"reply".to_string()));
    let mut ticks = until_usages(&mut live, 2).await;
    ticks.push(next_soon(&mut live).await);
    assert_eq!(
        reply_marks(&ticks),
        ["text \n\ntick", "reply", "text \n\ntick", "reply"],
    );

    live.prompt(&Prompt::from("delete it")).await.unwrap();
    let second = turn(&mut live).await;
    assert!(!reply_marks(&second).contains(&"reply".to_string()));
    no_event(&mut live).await;
}

#[tokio::test]
async fn live_reply_within_a_turn_is_not_flagged() {
    for fixture in [
        "turn_timer.jsonl",
        "turn_background_command.jsonl",
        "turn_background_no_wait.jsonl",
        "turn_list.jsonl",
    ] {
        let fake = Fake::new();
        fake.agy(vec![on("session/prompt", fake.jsonl(fixture))]);
        let mut live = started(&fake).await;
        live.prompt(&Prompt::from("hi")).await.unwrap();
        let events = turn(&mut live).await;
        assert!(
            !events.contains(&SessionEvent::ReplyArrived {}),
            "{fixture}: {events:#?}"
        );
        no_event(&mut live).await;
    }
}

#[tokio::test]
async fn live_reply_racing_a_prompt_is_not_flagged() {
    // Reply text comes after the turn ended, and its `usage_update` after the next prompt.
    let fake = Fake::new();
    fake.agy(vec![
        (
            "again".to_string(),
            vec![
                update(json!({"sessionUpdate": "usage_update", "used": 1, "size": 100})),
                json!({"jsonrpc": "2.0", "id": 4, "result": {"stopReason": "end_turn"}})
                    .to_string(),
            ],
        ),
        on(
            "session/prompt",
            vec![
                prompt_response(json!({"stopReason": "end_turn"})),
                update(chunk("late", None)),
            ],
        ),
    ]);
    let mut live = started(&fake).await;

    live.prompt(&Prompt::from("hi")).await.unwrap();
    let mut events = turn(&mut live).await;
    loop {
        let event = live.next_event().await.unwrap();
        let late = matches!(&event, SessionEvent::Text { delta, .. } if delta == "late");
        events.push(event);
        if late {
            break;
        }
    }
    live.prompt(&Prompt::from("again")).await.unwrap();
    events.extend(turn(&mut live).await);
    assert!(events.contains(&usage(1, 100)), "{events:#?}");
    assert!(
        !events.contains(&SessionEvent::ReplyArrived {}),
        "{events:#?}"
    );
    no_event(&mut live).await;
}

#[tokio::test]
async fn live_reply_needs_text_and_usage() {
    let usage_update = || update(json!({"sessionUpdate": "usage_update", "used": 1, "size": 100}));
    let cases = [
        // Only a `usage_update`.
        vec![usage_update()],
        // An empty chunk, then a `usage_update`.
        vec![update(chunk("", None)), usage_update()],
        // Text, and no `usage_update`.
        vec![update(chunk("late", None))],
    ];
    for after in cases {
        let fake = Fake::new();
        let mut lines = vec![prompt_response(json!({"stopReason": "end_turn"}))];
        lines.extend(after.clone());
        fake.agy(vec![on("session/prompt", lines)]);
        let mut live = started(&fake).await;
        live.prompt(&Prompt::from("hi")).await.unwrap();
        assert_eq!(
            turn(&mut live).await,
            vec![
                SessionEvent::TurnStarted {},
                SessionEvent::TurnEnded(TurnEnd::Done)
            ]
        );
        let mut events = Vec::new();
        while let Ok(event) = tokio::time::timeout(Duration::from_secs(1), live.next_event()).await
        {
            events.push(event.unwrap());
        }
        assert!(
            !events.contains(&SessionEvent::ReplyArrived {}),
            "{after:?}: {events:#?}"
        );
    }
}

/// `/compact`, with `instruction` when given.
fn compact(instruction: Option<&str>) -> HubCommand {
    HubCommand::Compact {
        instruction: instruction.map(str::to_string),
    }
}

fn compact_started() -> SessionEvent {
    SessionEvent::CompactStarted {
        trigger: Trigger::Manual,
    }
}

fn compact_ended(ok: bool) -> SessionEvent {
    SessionEvent::CompactEnded { ok }
}

/// Whether `events` has a `CompactStarted` or a `CompactEnded`.
fn has_compaction(events: &[SessionEvent]) -> bool {
    events.iter().any(|event| {
        matches!(
            event,
            SessionEvent::CompactStarted { .. } | SessionEvent::CompactEnded { .. }
        )
    })
}

#[tokio::test]
async fn live_compact_sends_session_prompt() {
    for (instruction, text) in [
        (Some("keep the greeting"), "/compact keep the greeting"),
        (None, "/compact"),
    ] {
        let fake = Fake::new();
        let cli = fake.agy(vec![]);
        let mut live = started(&fake).await;

        live.run_command(&compact(instruction)).await.unwrap();
        let sent = wait_sent(&cli, |line| line["method"] == "session/prompt").await;
        assert_eq!(sent["id"], json!(3));
        assert_eq!(
            sent["params"],
            json!({"sessionId": ID, "prompt": [{"type": "text", "text": text}]})
        );
        assert_eq!(live.next_event().await, Some(SessionEvent::TurnStarted {}));
        assert_eq!(live.next_event().await, Some(compact_started()));

        // Once agy has ended, the command is not sent and puts nothing.
        live.kill();
        assert!(matches!(
            live.next_event().await,
            Some(SessionEvent::Exited { .. })
        ));
        assert_eq!(
            live.run_command(&compact(instruction)).await,
            Err(DriverError::Exited)
        );
        assert_eq!(live.next_event().await, None);
    }
}

#[tokio::test]
async fn live_compaction_ends_with_the_turn() {
    // probe/agy-manual.jsonl lines 13-17 (agy 1.5.27): `/compact keep the greeting`; session
    // id replaced, the response's id made 3.
    let fake = Fake::new();
    fake.agy(vec![on("session/prompt", fake.jsonl("compact_turn.jsonl"))]);
    let mut live = started(&fake).await;
    live.run_command(&compact(Some("keep the greeting")))
        .await
        .unwrap();
    assert_eq!(
        turn(&mut live).await,
        vec![
            SessionEvent::TurnStarted {},
            compact_started(),
            usage(124198, 1048576),
            thinking(
                "m1",
                "確認內容已完成精簡並保留問候語。等待後續操作指令以繼續協助。\n\n"
            ),
            text(
                "m2",
                "已完成對話壓縮，並保留先前的開場互動內容。接下來需要我協助什麼？"
            ),
            usage(57240, 1048576),
            compact_ended(true),
            SessionEvent::TurnEnded(TurnEnd::Done),
        ]
    );

    // Interrupted: agy ends the turn `cancelled` (probe/agy-cancel.jsonl line 14).
    let fake = Fake::new();
    fake.agy(vec![
        on("session/prompt", vec![]),
        on(
            "session/cancel",
            vec![prompt_response(json!({"stopReason": "cancelled"}))],
        ),
    ]);
    let mut live = started(&fake).await;
    live.run_command(&compact(None)).await.unwrap();
    assert_eq!(live.next_event().await, Some(SessionEvent::TurnStarted {}));
    assert_eq!(live.next_event().await, Some(compact_started()));
    let reply = live.interrupt().await.unwrap();
    assert_eq!(reply.await, Ok(Ok(())));
    assert_eq!(
        turn(&mut live).await,
        vec![
            compact_ended(false),
            SessionEvent::TurnEnded(TurnEnd::Interrupted),
        ]
    );

    // Any other end fails the compaction; the turn ends as any turn does.
    let cases = [
        (
            result_of(&json!({"stopReason": "max_tokens"})),
            TurnEnd::Error {
                message: "stopped: max_tokens".to_string(),
            },
        ),
        (
            error_of("bad"),
            TurnEnd::Error {
                message: "bad".to_string(),
            },
        ),
        (
            result_of(&json!({})),
            TurnEnd::Error {
                message: "session/prompt response has no stopReason".to_string(),
            },
        ),
    ];
    for (response, end) in cases {
        let fake = Fake::new();
        fake.agy(vec![on("session/prompt", vec![response])]);
        let mut live = started(&fake).await;
        live.run_command(&compact(None)).await.unwrap();
        assert_eq!(
            turn(&mut live).await,
            vec![
                SessionEvent::TurnStarted {},
                compact_started(),
                compact_ended(false),
                SessionEvent::TurnEnded(end),
            ]
        );
    }

    // The first message of a new conversation: agy hands `/compact` to the model, which ends
    // the turn `end_turn`, so it counts as done (a misjudgment DESIGN-21 accepts).
    // probe/agy-first-compact.jsonl lines 8-16 (agy 1.5.27), session id replaced.
    let fake = Fake::new();
    fake.agy(vec![on(
        "session/prompt",
        fake.jsonl("compact_first.jsonl"),
    )]);
    let mut live = started(&fake).await;
    live.run_command(&compact(None)).await.unwrap();
    let events = turn(&mut live).await;
    assert!(
        events.contains(&SessionEvent::Title {
            title: "Compact Output Mode".to_string(),
            by_user: false,
        }),
        "{events:#?}"
    );
    assert_eq!(
        events[events.len() - 2..],
        [compact_ended(true), SessionEvent::TurnEnded(TurnEnd::Done)]
    );

    // A prompt's turn has no compaction, also after one and also when its text is `/compact`
    // (only `run_command` runs the Hub's command, ADR-21-1).
    let fake = Fake::new();
    fake.agy(vec![
        ("/compact".to_string(), fake.jsonl("compact_turn.jsonl")),
        on(
            "session/prompt",
            vec![result_of(&json!({"stopReason": "end_turn"}))],
        ),
    ]);
    let mut live = started(&fake).await;
    live.run_command(&compact(None)).await.unwrap();
    assert!(has_compaction(&turn(&mut live).await));
    live.prompt(&Prompt::from("hi")).await.unwrap();
    assert_eq!(
        turn(&mut live).await,
        vec![
            SessionEvent::TurnStarted {},
            SessionEvent::TurnEnded(TurnEnd::Done),
        ]
    );

    let fake = Fake::new();
    fake.agy(vec![on(
        "session/prompt",
        vec![result_of(&json!({"stopReason": "end_turn"}))],
    )]);
    let mut live = started(&fake).await;
    live.prompt(&Prompt::from("hi")).await.unwrap();
    assert!(!has_compaction(&turn(&mut live).await));

    let fake = Fake::new();
    fake.agy(vec![(
        "/compact".to_string(),
        fake.jsonl("compact_turn.jsonl"),
    )]);
    let mut live = started(&fake).await;
    live.prompt(&Prompt::from("/compact")).await.unwrap();
    let events = turn(&mut live).await;
    assert!(!has_compaction(&events), "{events:#?}");
    assert_eq!(events.last(), Some(&SessionEvent::TurnEnded(TurnEnd::Done)));
}

/// The picture call `id` as agy 1.5.27 printed it (`turn_picture.jsonl`), its call and result.
fn picture_events(id: &str, ok: bool, output: String, shown: Option<&str>) -> [SessionEvent; 2] {
    let input = json!({
        "Arguments": {"path": PICTURE_PATH, "title": PICTURE_TITLE},
        "ServerName": "alweice-hub",
        "ToolName": "render_html"
    });
    [
        SessionEvent::ToolCall {
            tool_call_id: id.into(),
            title: PICTURE_TITLE.into(),
            kind: Some(ToolKind::Picture),
            target: Some(PICTURE_TITLE.into()),
            input: hub_agent_base::session::input_json(&input),
            diff: None,
            todos: None,
            picture: Some(Box::new(PictureCall {
                path: PICTURE_PATH.into(),
                title: Some(PICTURE_TITLE.into()),
            })),
            truncated: false,
        },
        SessionEvent::ToolResult {
            tool_call_id: id.into(),
            ok,
            output: Some(output),
            diff: None,
            title: Some(PICTURE_TITLE.into()),
            kind: Some(ToolKind::Picture),
            target: Some(PICTURE_TITLE.into()),
            todos: None,
            picture: shown.map(|id| Box::new(PictureShown { id: id.into() })),
            truncated: false,
        },
    ]
}

fn has_picture(event: &SessionEvent) -> bool {
    matches!(
        event,
        SessionEvent::ToolCall {
            picture: Some(_),
            ..
        } | SessionEvent::ToolResult {
            picture: Some(_),
            ..
        }
    )
}

fn picture_card_events(events: &[SessionEvent], id: &str) -> Vec<SessionEvent> {
    events
        .iter()
        .filter(|event| match event {
            SessionEvent::ToolCall { tool_call_id, .. }
            | SessionEvent::ToolResult { tool_call_id, .. } => tool_call_id == id,
            _ => false,
        })
        .cloned()
        .collect()
}

#[tokio::test]
async fn live_picture_calls() {
    // probe/agy-probe9.jsonl lines 7-51 (agy 1.5.27), session id replaced: the picture tool
    // refused the first call and showed the picture on the second; the turn also writes and
    // reads files.
    let fake = Fake::new();
    fake.agy(vec![on("session/prompt", fake.jsonl("turn_picture.jsonl"))]);
    let mut live = started(&fake).await;
    live.prompt(&Prompt::from("請畫一張使用者登入流程圖"))
        .await
        .unwrap();
    let events = turn(&mut live).await;

    let failed = "call_1531491226780995126";
    let shown = "call_16205888105525964463";
    assert_eq!(
        picture_card_events(&events, failed),
        picture_events(failed, false, PICTURE_REFUSED.into(), None)
    );
    assert_eq!(
        picture_card_events(&events, shown),
        picture_events(
            shown,
            true,
            format!("Shown in the conversation as picture {PICTURE_ID}."),
            Some(PICTURE_ID)
        )
    );
    // Every other event is as before: no picture, and other tools are not picture cards.
    let others: Vec<&SessionEvent> = events
        .iter()
        .filter(|event| {
            picture_card_events(std::slice::from_ref(event), failed).is_empty()
                && picture_card_events(std::slice::from_ref(event), shown).is_empty()
        })
        .collect();
    assert!(
        others
            .iter()
            .any(|event| matches!(event, SessionEvent::ToolCall { .. })),
        "{others:#?}"
    );
    for event in others {
        assert!(!has_picture(event), "{event:?}");
        assert!(
            !matches!(
                event,
                SessionEvent::ToolCall {
                    kind: Some(ToolKind::Picture),
                    ..
                } | SessionEvent::ToolResult {
                    kind: Some(ToolKind::Picture),
                    ..
                }
            ),
            "{event:?}"
        );
    }

    // Folded, the same items as the history's replay of the same session.
    let pictures: Vec<Item> = hub_agent_base::session::fold(&events)
        .into_iter()
        .filter(|item| {
            matches!(
                item,
                Item::Tool {
                    picture: Some(_),
                    ..
                }
            )
        })
        .collect();
    assert_eq!(pictures, agy_picture_items());
}

#[tokio::test]
async fn live_other_mcp_tool_is_plain() {
    // The picture call of `turn_picture.jsonl` (line 22), but for another server or tool.
    let fake = Fake::new();
    let lines = fake.jsonl("turn_picture.jsonl");
    let mut call: Value = serde_json::from_str(&lines[21]).unwrap();
    assert_eq!(call["params"]["update"]["name"], "call_mcp_tool");
    let mut end: Value = serde_json::from_str(&lines[22]).unwrap();
    assert_eq!(end["params"]["update"]["status"], "failed");
    let mut cases = Vec::new();
    for (key, value) in [("ServerName", "other"), ("ToolName", "other")] {
        for line in [&mut call, &mut end] {
            for field in ["rawInput", "args"] {
                line["params"]["update"][field][key] = json!(value);
            }
        }
        cases.push((call.clone(), end.clone()));
        for line in [&mut call, &mut end] {
            for field in ["rawInput", "args"] {
                line["params"]["update"][field]["ServerName"] = json!("alweice-hub");
                line["params"]["update"][field]["ToolName"] = json!("render_html");
            }
        }
    }
    let turn_end = lines.last().unwrap().clone();
    for (call, end) in cases {
        let fake = Fake::new();
        fake.agy(vec![on(
            "session/prompt",
            vec![call.to_string(), end.to_string(), turn_end.clone()],
        )]);
        let mut live = started(&fake).await;
        live.prompt(&Prompt::from("hi")).await.unwrap();
        let events: Vec<SessionEvent> = turn(&mut live)
            .await
            .into_iter()
            .filter(|e| {
                matches!(
                    e,
                    SessionEvent::ToolCall { .. } | SessionEvent::ToolResult { .. }
                )
            })
            .collect();
        let title = "MCP Tool render_html";
        let input = hub_agent_base::session::input_json(&call["params"]["update"]["rawInput"]);
        let id = "call_1531491226780995126";
        assert_eq!(
            events,
            [
                SessionEvent::ToolCall {
                    tool_call_id: id.into(),
                    title: title.into(),
                    kind: Some(ToolKind::Execute),
                    target: Some(title.into()),
                    input,
                    diff: None,
                    todos: None,
                    picture: None,
                    truncated: false,
                },
                SessionEvent::ToolResult {
                    tool_call_id: id.into(),
                    ok: false,
                    output: Some(PICTURE_REFUSED.into()),
                    diff: None,
                    title: Some(title.into()),
                    kind: Some(ToolKind::Execute),
                    target: Some(title.into()),
                    todos: None,
                    picture: None,
                    truncated: false,
                },
            ],
            "{call}"
        );
    }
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

/// The `initialize` result agy really sends, every capability declared.
fn capable_init(fake: &Fake) -> Value {
    // probe/agy-probe1.jsonl line 2 (agy 1.5.27): the initialize result agy really sends
    fake.json("initialize_capable.json")
}

/// The `mcpServers` of `mcp`.
fn mcp_servers(mcp: &AgentMcpSpec) -> Value {
    json!([{
        "type": "http",
        "name": "alweice-hub",
        "url": "http://127.0.0.1:7801/mcp",
        "headers": [{"name": "Authorization", "value": format!("Bearer {}", mcp.key)}],
    }])
}

/// A fake `agy` answering `initialize` with `init`; started with `agent_mcp` (going on with
/// [`ID`] when `resume`); its `Ready` (after the history) taken. The params of the
/// `session/new` or `session/load` it was sent.
async fn mount_params(init: &Value, agent_mcp: Option<AgentMcpSpec>, resume: bool) -> Value {
    let fake = Fake::new();
    let cli = fake.agy(vec![init_rule(&init.to_string())]);
    let mut live = fake
        .start_with(resume.then_some(ID), agent_mcp)
        .await
        .unwrap();
    if resume {
        assert!(matches!(
            live.next_event().await,
            Some(SessionEvent::History { .. })
        ));
    }
    assert_eq!(live.next_event().await, Some(fixture_ready()));
    let method = if resume {
        "session/load"
    } else {
        "session/new"
    };
    wait_sent(&cli, |l| l["method"] == method).await["params"].clone()
}

/// What the agent gets of the Hub's MCP server is not for its environment, which every program it
/// runs can read.
#[tokio::test]
async fn live_start_env_has_no_agent_mcp() {
    let fake = Fake::new();
    let cli = fake.agy(vec![init_rule(&capable_init(&fake).to_string())]);
    let live = fake.start(None).await.unwrap();
    let without = read_recording(&cli).unwrap().env;
    drop(live);
    let mcp = agent_mcp(&fake.work.join("hub data"));
    let live = fake.start_with(None, Some(mcp.clone())).await.unwrap();
    let with = read_recording(&cli).unwrap().env;
    drop(live);
    assert_eq!(with, without);
    let of_mcp = |value: &&String| value.contains(&mcp.key) || value.contains(&mcp.mcp_url);
    assert_eq!(with.values().find(of_mcp), None);
}

#[tokio::test]
async fn live_new_session_mounts_the_agent_mcp() {
    let fake = Fake::new();
    let mcp = agent_mcp(&fake.work.join("hub data"));
    let cli = fake.agy(vec![init_rule(&capable_init(&fake).to_string())]);
    let mut live = fake.start_with(None, Some(mcp.clone())).await.unwrap();
    assert_eq!(live.next_event().await, Some(fixture_ready()));
    let sent = wait_sent(&cli, |l| l["method"] == "session/new").await;
    assert_eq!(
        sent["params"],
        json!({
            "cwd": fake.cwd(),
            "mcpServers": mcp_servers(&mcp),
            "additionalDirectories": [mcp.extra_dirs[0].to_string_lossy()],
            "_meta": {"antigravity": {"systemPrompt": {"append": "# Alweice Hub\n\nline two\n"}}},
        })
    );
}

#[tokio::test]
async fn live_load_session_mounts_the_agent_mcp() {
    let fake = Fake::new();
    let mcp = agent_mcp(&fake.work.join("hub data"));
    let cli = fake.agy(vec![init_rule(&capable_init(&fake).to_string())]);
    let mut live = fake.start_with(Some(ID), Some(mcp.clone())).await.unwrap();
    assert!(matches!(
        live.next_event().await,
        Some(SessionEvent::History { .. })
    ));
    assert_eq!(live.next_event().await, Some(fixture_ready()));
    let sent = wait_sent(&cli, |l| l["method"] == "session/load").await;
    // No guide: agy keeps it with the session.
    assert_eq!(
        sent["params"],
        json!({
            "sessionId": ID,
            "cwd": fake.cwd(),
            "mcpServers": mcp_servers(&mcp),
            "additionalDirectories": [mcp.extra_dirs[0].to_string_lossy()],
        })
    );
}

#[tokio::test]
async fn live_agent_mcp_follows_the_capabilities() {
    let root = tempfile::tempdir().unwrap();
    let mcp = agent_mcp(root.path());
    let capable = capable_init(&Fake::new());
    let keys = |params: &Value| -> Vec<String> {
        let mut keys: Vec<String> = params.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        keys
    };

    // MCP over HTTP only: only `mcpServers`.
    let mut http_only = capable.clone();
    let caps = &mut http_only["agentCapabilities"];
    caps["sessionCapabilities"]
        .as_object_mut()
        .unwrap()
        .remove("additionalDirectories");
    caps.as_object_mut().unwrap().remove("_meta");
    let params = mount_params(&http_only, Some(mcp.clone()), false).await;
    assert_eq!(keys(&params), ["cwd", "mcpServers"]);
    assert_eq!(params["mcpServers"], mcp_servers(&mcp));

    // MCP over HTTP and the guide, no folders: `mcpServers` and `_meta`.
    let mut with_guide = capable.clone();
    with_guide["agentCapabilities"]["sessionCapabilities"]
        .as_object_mut()
        .unwrap()
        .remove("additionalDirectories");
    let params = mount_params(&with_guide, Some(mcp.clone()), false).await;
    assert_eq!(keys(&params), ["_meta", "cwd", "mcpServers"]);
    assert_eq!(
        params["_meta"],
        json!({"antigravity": {"systemPrompt": {"append": mcp.guide_text}}})
    );

    // No MCP over HTTP (`false`, or not declared as in INIT_RESULT): nothing, as before.
    let mut http_false = capable.clone();
    http_false["agentCapabilities"]["mcpCapabilities"]["http"] = json!(false);
    let init_result: Value = serde_json::from_str(INIT_RESULT).unwrap();
    for init in [&http_false, &init_result] {
        let params = mount_params(init, Some(mcp.clone()), false).await;
        assert_eq!(params["mcpServers"], json!([]));
        assert_eq!(keys(&params), ["cwd", "mcpServers"]);
    }

    // No `agent_mcp`, every capability declared: new and load as before.
    let params = mount_params(&capable, None, false).await;
    assert_eq!(keys(&params), ["cwd", "mcpServers"]);
    assert_eq!(params["mcpServers"], json!([]));
    let params = mount_params(&capable, None, true).await;
    assert_eq!(keys(&params), ["cwd", "mcpServers", "sessionId"]);
    assert_eq!(params["mcpServers"], json!([]));
}

// Prompts given while a turn runs. The `add_*.jsonl` and `compact_answer.jsonl` fixtures are what
// agy 1.6.3 and 1.6.4 printed, cut down: session id and thoughts replaced, ids as the client
// counts them.

const GO: &str = "Run this one shell command";
const A: &str = "New message A";
const B: &str = "New message B";
const C: &str = "New message C";

/// A rule answering the lines that hold `text`.
fn at(text: &str, out: Vec<String>) -> (String, Vec<String>) {
    (text.to_string(), out)
}

/// The response with `stopReason` `stop` to the request `id`.
fn stopped(id: u64, stop: &str) -> String {
    json!({"jsonrpc": "2.0", "id": id, "result": {"stopReason": stop}}).to_string()
}

fn refused(id: u64, message: &str) -> String {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32603, "message": message}}).to_string()
}

fn taken(prompt_id: &str, mid_turn: bool) -> SessionEvent {
    SessionEvent::PromptTaken {
        prompt_id: prompt_id.to_string(),
        mid_turn,
    }
}

fn dropped(prompt_id: &str, reason: Option<&str>) -> SessionEvent {
    SessionEvent::PromptDropped {
        prompt_id: prompt_id.to_string(),
        reason: reason.map(str::to_string),
    }
}

fn turn_error(message: &str) -> SessionEvent {
    SessionEvent::TurnEnded(TurnEnd::Error {
        message: message.to_string(),
    })
}

/// Reads on, with no event to come, until the fake has read `text`.
async fn quiet_until_sent(live: &mut Box<dyn LiveSession>, cli: &Path, text: &str) {
    let started = Instant::now();
    while !recorded(cli).iter().any(|l| l.to_string().contains(text)) {
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "{text} not sent"
        );
        let got = tokio::time::timeout(Duration::from_millis(50), live.next_event()).await;
        assert!(got.is_err(), "{got:?}");
    }
}

/// What the fake read after the start: the text of each prompt, else the mode or the method.
fn sent_texts(cli: &Path) -> Vec<String> {
    recorded(cli)
        .iter()
        .skip_while(|line| line["method"] != "session/prompt")
        .map(|line| {
            let params = &line["params"];
            [
                &params["prompt"][0]["text"],
                &params["modeId"],
                &line["method"],
            ]
            .into_iter()
            .find_map(Value::as_str)
            .unwrap()
            .to_string()
        })
        .collect()
}

#[tokio::test]
async fn live_add_prompts_go_out_one_by_one() {
    // The switches of mode only make the fake print the next lines.
    let fake = Fake::new();
    let cli = fake.agy(vec![
        at(GO, fake.jsonl("add_running.jsonl")),
        at("first", vec![stopped(3, "end_turn")]),
        at("second", vec![stopped(4, "end_turn")]),
        at(C, vec![stopped(6, "end_turn"), stopped(8, "end_turn")]),
    ]);
    let mut live = started(&fake).await;
    live.prompt(&Prompt::from(GO)).await.unwrap();
    until_usages(&mut live, 2).await;
    assert!(matches!(
        next_soon(&mut live).await,
        SessionEvent::ToolCall { .. }
    ));

    live.add_prompt("a", &Prompt::from(A)).await.unwrap();
    live.add_prompt("b", &Prompt::from(B)).await.unwrap();
    live.add_prompt("c", &Prompt::from(C)).await.unwrap();
    let _first = live.set_mode("first").await.unwrap();
    quiet_until_sent(&mut live, &cli, B).await;
    let _second = live.set_mode("second").await.unwrap();
    assert_eq!(
        turn(&mut live).await,
        vec![
            taken("a", true),
            taken("b", true),
            taken("c", true),
            SessionEvent::TurnEnded(TurnEnd::Done),
        ]
    );
    assert_eq!(sent_texts(&cli), [GO, A, "first", B, "second", C]);
}

/// The rules of the recording where three prompts are given while a command runs.
fn three_while_running(fake: &Fake) -> Vec<(String, Vec<String>)> {
    let mut rest = vec![stopped(5, "end_turn")];
    rest.extend(fake.jsonl("add_running_read.jsonl"));
    vec![
        at(GO, fake.jsonl("add_running.jsonl")),
        at(A, vec![stopped(3, "end_turn")]),
        at(B, vec![stopped(4, "end_turn")]),
        at(C, rest),
    ]
}

#[tokio::test]
async fn live_a_turn_ends_with_its_last_prompt() {
    let fake = Fake::new();
    fake.agy(three_while_running(&fake));
    let mut live = started(&fake).await;
    live.prompt(&Prompt::from(GO)).await.unwrap();
    for (id, text) in [("a", A), ("b", B), ("c", C)] {
        live.add_prompt(id, &Prompt::from(text)).await.unwrap();
    }
    let events = turn(&mut live).await;
    let starts = events
        .iter()
        .filter(|e| matches!(e, SessionEvent::TurnStarted {}))
        .count();
    assert_eq!(starts, 1);
    assert!(events.contains(&usage(16334, 1048576)), "{events:#?}");
    assert_eq!(events.last(), Some(&SessionEvent::TurnEnded(TurnEnd::Done)));
    no_event(&mut live).await;
}

#[tokio::test]
async fn live_everything_is_read_when_the_turn_ends() {
    let fake = Fake::new();
    fake.agy(vec![
        at(A, vec![stopped(3, "end_turn")]),
        at(B, vec![stopped(4, "end_turn"), stopped(5, "end_turn")]),
    ]);
    let mut live = started(&fake).await;
    live.prompt(&Prompt::from(GO)).await.unwrap();
    live.add_prompt("a", &Prompt::from(A)).await.unwrap();
    live.add_prompt("b", &Prompt::from(B)).await.unwrap();
    assert_eq!(
        turn(&mut live).await,
        vec![
            SessionEvent::TurnStarted {},
            taken("a", true),
            taken("b", true),
            SessionEvent::TurnEnded(TurnEnd::Done),
        ]
    );
}

#[tokio::test]
async fn live_add_prompt_after_the_turn() {
    let fake = Fake::new();
    let cli = fake.agy(vec![
        at(A, vec![stopped(3, "end_turn"), stopped(4, "end_turn")]),
        at(B, vec![stopped(5, "end_turn")]),
    ]);
    let mut live = started(&fake).await;
    live.prompt(&Prompt::from(GO)).await.unwrap();
    live.add_prompt("a", &Prompt::from(A)).await.unwrap();
    assert_eq!(live.next_event().await, Some(SessionEvent::TurnStarted {}));
    assert_eq!(live.next_event().await, Some(taken("a", true)));
    // The turn has ended, but its `TurnEnded` is still to be handed out.
    live.add_prompt("b", &Prompt::from(B)).await.unwrap();
    assert_eq!(
        turn(&mut live).await,
        vec![SessionEvent::TurnEnded(TurnEnd::Done)]
    );
    assert_eq!(
        turn(&mut live).await,
        vec![
            SessionEvent::TurnStarted {},
            taken("b", false),
            SessionEvent::TurnEnded(TurnEnd::Done),
        ]
    );
    assert_eq!(sent_texts(&cli), [GO, A, B]);
}

#[tokio::test]
async fn live_refused_add_prompt() {
    let cases = [
        // The prompt before it is not answered yet: that one ends the turn again.
        (
            vec![refused(4, "busy"), stopped(3, "end_turn")],
            SessionEvent::TurnEnded(TurnEnd::Done),
        ),
        // It is, and no other prompt waits.
        (
            vec![stopped(3, "end_turn"), refused(4, "busy")],
            turn_error("busy"),
        ),
    ];
    for (lines, end) in cases {
        let fake = Fake::new();
        fake.agy(vec![at(A, lines)]);
        let mut live = started(&fake).await;
        live.prompt(&Prompt::from(GO)).await.unwrap();
        live.add_prompt("a", &Prompt::from(A)).await.unwrap();
        assert_eq!(
            turn(&mut live).await,
            vec![
                SessionEvent::TurnStarted {},
                dropped("a", Some("busy")),
                end
            ]
        );
    }

    let fake = Fake::new();
    fake.agy(vec![]);
    let mut live = started(&fake).await;
    live.kill();
    assert!(matches!(
        live.next_event().await,
        Some(SessionEvent::Exited { .. })
    ));
    assert_eq!(
        live.add_prompt("a", &Prompt::from(A)).await,
        Err(DriverError::Exited)
    );
    assert_eq!(live.next_event().await, None);
}

#[tokio::test]
async fn live_a_refused_prompt_lets_the_next_go() {
    for lines in [
        vec![stopped(4, "end_turn"), refused(5, "busy")],
        vec![refused(5, "busy"), stopped(4, "end_turn")],
    ] {
        let fake = Fake::new();
        let cli = fake.agy(vec![
            at(A, vec![stopped(3, "end_turn")]),
            at(B, lines),
            at(C, vec![stopped(6, "end_turn")]),
        ]);
        let mut live = started(&fake).await;
        live.prompt(&Prompt::from(GO)).await.unwrap();
        for (id, text) in [("a", A), ("b", B), ("c", C)] {
            live.add_prompt(id, &Prompt::from(text)).await.unwrap();
        }
        assert_eq!(
            turn(&mut live).await,
            vec![
                SessionEvent::TurnStarted {},
                dropped("b", Some("busy")),
                taken("a", true),
                taken("c", true),
                SessionEvent::TurnEnded(TurnEnd::Done),
            ]
        );
        assert_eq!(sent_texts(&cli), [GO, A, B, C]);
        no_event(&mut live).await;
    }
}

#[tokio::test]
async fn live_add_prompt_while_compacting() {
    let fake = Fake::new();
    let mut next = fake.jsonl("compact_next.jsonl");
    next.pop();
    let cli = fake.agy(vec![
        at("first", fake.jsonl("compact_answer.jsonl")),
        at(A, next),
        at(B, vec![stopped(5, "end_turn"), stopped(6, "end_turn")]),
    ]);
    let mut live = started(&fake).await;
    live.run_command(&compact(None)).await.unwrap();
    assert_eq!(live.next_event().await, Some(SessionEvent::TurnStarted {}));
    assert_eq!(live.next_event().await, Some(compact_started()));
    live.add_prompt("a", &Prompt::from(A)).await.unwrap();
    live.add_prompt("b", &Prompt::from(B)).await.unwrap();
    no_event(&mut live).await;
    assert_eq!(sent_texts(&cli), ["/compact"]);

    // The switch of mode (id 4) makes the fake answer `/compact`, so the prompts are 5 and 6.
    let _first = live.set_mode("first").await.unwrap();
    assert_eq!(
        turn(&mut live).await,
        vec![
            usage(21315, 1048576),
            compact_ended(true),
            SessionEvent::TurnEnded(TurnEnd::Done),
        ]
    );
    assert_eq!(live.next_event().await, Some(SessionEvent::TurnStarted {}));
    assert_eq!(live.next_event().await, Some(taken("a", false)));
    let events = turn(&mut live).await;
    assert!(events.contains(&text("step-7", "5")), "{events:#?}");
    assert!(events.contains(&taken("b", true)), "{events:#?}");
    assert_eq!(events.last(), Some(&SessionEvent::TurnEnded(TurnEnd::Done)));
    assert_eq!(sent_texts(&cli), ["/compact", "first", A, B]);

    let fake = Fake::new();
    let cli = fake.agy(vec![at("first", vec![refused(3, "bad")])]);
    let mut live = started(&fake).await;
    live.run_command(&compact(None)).await.unwrap();
    live.add_prompt("a", &Prompt::from(A)).await.unwrap();
    live.add_prompt("b", &Prompt::from(B)).await.unwrap();
    let _first = live.set_mode("first").await.unwrap();
    assert_eq!(
        turn(&mut live).await,
        vec![
            SessionEvent::TurnStarted {},
            compact_started(),
            compact_ended(false),
            dropped("a", None),
            dropped("b", None),
            turn_error("bad"),
        ]
    );
    no_event(&mut live).await;
    assert_eq!(sent_texts(&cli), ["/compact", "first"]);
}

#[tokio::test]
async fn live_add_prompt_after_an_interrupt() {
    // agy has not ended the turn yet: the prompt starts the next one.
    let fake = Fake::new();
    let cli = fake.agy(vec![
        on("session/cancel", vec![stopped(3, "cancelled")]),
        at(A, vec![stopped(4, "end_turn")]),
    ]);
    let mut live = started(&fake).await;
    live.prompt(&Prompt::from(GO)).await.unwrap();
    assert_eq!(live.interrupt().await.unwrap().await, Ok(Ok(())));
    live.add_prompt("a", &Prompt::from(A)).await.unwrap();
    assert_eq!(
        turn(&mut live).await,
        vec![
            SessionEvent::TurnStarted {},
            SessionEvent::TurnEnded(TurnEnd::Interrupted),
        ]
    );
    assert_eq!(
        turn(&mut live).await,
        vec![
            SessionEvent::TurnStarted {},
            taken("a", false),
            SessionEvent::TurnEnded(TurnEnd::Done),
        ]
    );
    assert_eq!(sent_texts(&cli), [GO, "session/cancel", A]);
}

#[tokio::test]
async fn live_send_now_is_not_supported() {
    let fake = Fake::new();
    fake.agy(vec![]);
    let mut live = started(&fake).await;
    assert!(!live.can_send_now());
    for force in [false, true] {
        assert!(matches!(
            live.send_now(force).await,
            Err(DriverError::Rejected(_))
        ));
    }
}

/// A `usage_update` that ends a step.
fn step_end(used: u64) -> String {
    update(json!({
        "sessionUpdate": "usage_update", "used": used, "size": 100,
        "_meta": {"antigravity": {"turnUsage": {"totalTokens": used}}},
    }))
}

fn call_line(id: &str, name: &str, status: &str, input: Value) -> String {
    update(json!({
        "sessionUpdate": "tool_call", "toolCallId": id, "name": name, "status": status,
        "kind": "execute", "title": id, "rawInput": input,
    }))
}

fn call_end(id: &str, status: &str) -> String {
    update(json!({"sessionUpdate": "tool_call_update", "toolCallId": id, "status": status}))
}

/// Text, usage, tool calls and prompts read, one short mark each, in order.
fn step_marks(events: &[SessionEvent]) -> Vec<String> {
    let mut marks: Vec<String> = Vec::new();
    for event in events {
        let mark = match event {
            SessionEvent::Text { message_id, .. } => message_id.clone(),
            SessionEvent::Thinking { .. } => "thinking".to_string(),
            SessionEvent::Usage { used, .. } => format!("usage {used}"),
            SessionEvent::ToolCall { .. } => "call".to_string(),
            SessionEvent::ToolResult { .. } => "result".to_string(),
            SessionEvent::PromptTaken {
                prompt_id,
                mid_turn: true,
            } => format!("taken {prompt_id}"),
            SessionEvent::Background { .. } => continue,
            SessionEvent::RequestClosed { .. } => "closed".to_string(),
            SessionEvent::TurnEnded(TurnEnd::Done) => "end".to_string(),
            other => format!("{other:?}"),
        };
        // The chunks of one message are one mark.
        if marks.last() != Some(&mark) {
            marks.push(mark);
        }
    }
    marks
}

/// Reads events up to the first tool call.
async fn until_call(live: &mut Box<dyn LiveSession>) {
    while !matches!(next_soon(live).await, SessionEvent::ToolCall { .. }) {}
}

#[tokio::test]
async fn live_read_after_a_running_tool() {
    let fake = Fake::new();
    fake.agy(three_while_running(&fake));
    let mut live = started(&fake).await;
    live.prompt(&Prompt::from(GO)).await.unwrap();
    until_call(&mut live).await;
    for (id, text) in [("a", A), ("b", B), ("c", C)] {
        live.add_prompt(id, &Prompt::from(text)).await.unwrap();
    }
    assert_eq!(
        step_marks(&turn(&mut live).await),
        [
            "taken a",
            "taken b",
            "taken c",
            "step-6",
            "usage 15680",
            "result",
            "step-8",
            "usage 16334",
            "end",
        ]
    );
}

#[tokio::test]
async fn live_read_after_the_step_being_written() {
    // While agy writes text. The recorded step runs no tool, so one is put after its usage: it
    // belongs to that step.
    let fake = Fake::new();
    let mut rest = fake.jsonl("add_writing_read.jsonl");
    let usage_at = rest
        .iter()
        .position(|l| l.contains("usage_update"))
        .unwrap();
    rest.splice(
        usage_at + 1..usage_at + 1,
        [
            call_line("c1", "list_dir", "in_progress", json!({})),
            call_end("c1", "completed"),
        ],
    );
    fake.agy(vec![at(GO, fake.jsonl("add_writing.jsonl")), at(A, rest)]);
    let mut live = started(&fake).await;
    live.prompt(&Prompt::from(GO)).await.unwrap();
    while !matches!(next_soon(&mut live).await, SessionEvent::Text { .. }) {}
    live.add_prompt("a", &Prompt::from(A)).await.unwrap();
    assert_eq!(
        step_marks(&turn(&mut live).await),
        [
            "step-1",
            "usage 23703",
            "call",
            "result",
            "taken a",
            "step-3",
            "usage 23879",
            "end",
        ]
    );

    // Before agy has put out anything.
    let fake = Fake::new();
    fake.agy(vec![
        at(GO, fake.jsonl("add_early.jsonl")),
        at(A, fake.jsonl("add_early_read.jsonl")),
    ]);
    let mut live = started(&fake).await;
    live.prompt(&Prompt::from(GO)).await.unwrap();
    until_usages(&mut live, 1).await;
    live.add_prompt("a", &Prompt::from(A)).await.unwrap();
    assert_eq!(
        step_marks(&turn(&mut live).await),
        [
            "thinking",
            "step-1",
            "usage 17052",
            "taken a",
            "step-3",
            "usage 17244",
            "end",
        ]
    );
}

#[tokio::test]
async fn live_read_by_a_step_without_text() {
    let fake = Fake::new();
    fake.agy(vec![
        at(GO, fake.jsonl("add_running.jsonl")),
        at(
            A,
            vec![
                stopped(3, "end_turn"),
                call_end("call_16540000305283648267", "completed"),
                step_end(20),
                call_line("c2", "list_dir", "in_progress", json!({})),
                call_end("c2", "completed"),
                stopped(4, "end_turn"),
            ],
        ),
    ]);
    let mut live = started(&fake).await;
    live.prompt(&Prompt::from(GO)).await.unwrap();
    until_call(&mut live).await;
    live.add_prompt("a", &Prompt::from(A)).await.unwrap();
    assert_eq!(
        step_marks(&turn(&mut live).await),
        ["result", "taken a", "usage 20", "call", "result", "end"]
    );
}

/// What agy puts out after the prompt A when two steps follow, without the answer that ends the
/// turn.
fn two_steps(first_id: u64) -> Vec<String> {
    vec![
        stopped(first_id, "end_turn"),
        update(chunk("one", Some("step-91"))),
        step_end(21),
        update(chunk("two", Some("step-92"))),
        step_end(22),
        stopped(first_id + 1, "end_turn"),
    ]
}

const READ_LATE: [&str; 6] = [
    "step-91", "usage 21", "taken a", "step-92", "usage 22", "end",
];

#[tokio::test]
async fn live_read_when_it_is_unclear() {
    let calls = [
        // agy waited 1 ms for it, then moved it to the background and went on.
        call_line(
            "c1",
            "run_command",
            "in_progress",
            json!({"CommandLine": "sleep 40", "WaitMsBeforeAsync": 1}),
        ),
        // agy never waits for a timer.
        call_line("c1", "schedule", "in_progress", json!({"Prompt": "tick"})),
        // A subagent's.
        call_line(&format!("{ID}:c1"), "list_dir", "in_progress", json!({})),
    ];
    for call in calls {
        let fake = Fake::new();
        fake.agy(vec![at(GO, vec![step_end(20), call]), at(A, two_steps(3))]);
        let mut live = started(&fake).await;
        live.prompt(&Prompt::from(GO)).await.unwrap();
        until_call(&mut live).await;
        tokio::time::sleep(Duration::from_millis(20)).await;
        live.add_prompt("a", &Prompt::from(A)).await.unwrap();
        assert_eq!(step_marks(&turn(&mut live).await), READ_LATE);
    }

    // The call was left open by the turn before.
    let fake = Fake::new();
    let left = || call_line("c1", "list_dir", "in_progress", json!({}));
    fake.agy(vec![
        at(GO, vec![step_end(20), left(), stopped(3, "end_turn")]),
        at("again", vec![left()]),
        at(A, two_steps(4)),
    ]);
    let mut live = started(&fake).await;
    live.prompt(&Prompt::from(GO)).await.unwrap();
    turn(&mut live).await;
    live.prompt(&Prompt::from("again")).await.unwrap();
    until_call(&mut live).await;
    live.add_prompt("a", &Prompt::from(A)).await.unwrap();
    assert_eq!(step_marks(&turn(&mut live).await), READ_LATE);
}

#[tokio::test]
async fn live_prompts_are_read_in_order() {
    // The first comes between a step's usage and its tool call, so it is unclear which step sees
    // it; the second comes while the tool runs. The second is not told before the first.
    let fake = Fake::new();
    fake.agy(vec![
        at(GO, vec![step_end(20)]),
        at(
            A,
            vec![
                stopped(3, "end_turn"),
                call_line("c1", "list_dir", "in_progress", json!({})),
            ],
        ),
        at(B, two_steps(4)),
    ]);
    let mut live = started(&fake).await;
    live.prompt(&Prompt::from(GO)).await.unwrap();
    until_usages(&mut live, 1).await;
    live.add_prompt("a", &Prompt::from(A)).await.unwrap();
    until_call(&mut live).await;
    live.add_prompt("b", &Prompt::from(B)).await.unwrap();
    assert_eq!(
        step_marks(&turn(&mut live).await),
        [
            "step-91", "usage 21", "taken a", "taken b", "step-92", "usage 22", "end",
        ]
    );
}

#[tokio::test]
async fn live_add_prompt_waits_for_an_answer() {
    // Hand-written: agy 1.6.4 ran every command tried in its default mode without asking.
    let fake = Fake::new();
    let cli = fake.agy(vec![
        at(
            GO,
            vec![
                step_end(20),
                call_line("c1", "run_command", "pending", json!({"CommandLine": "x"})),
                permission_request(&fake, json!("p1")),
            ],
        ),
        at(A, vec![stopped(3, "end_turn")]),
        at(
            "reject-once",
            vec![
                call_end("c1", "failed"),
                update(chunk("ok", Some("step-3"))),
                step_end(21),
                stopped(4, "end_turn"),
            ],
        ),
    ]);
    let mut live = started(&fake).await;
    live.prompt(&Prompt::from(GO)).await.unwrap();
    until_call(&mut live).await;
    assert_eq!(live.next_event().await, Some(fixture_request("q1")));
    live.add_prompt("a", &Prompt::from(A)).await.unwrap();
    wait_sent(&cli, |line| line["id"] == json!(4)).await;
    no_event(&mut live).await;

    let reject = Answer::Option {
        option_id: "reject-once".to_string(),
    };
    live.answer("q1", reject).await.unwrap();
    assert_eq!(
        step_marks(&turn(&mut live).await),
        ["closed", "result", "taken a", "step-3", "usage 21", "end"]
    );
}

fn deferred(prompt_id: &str) -> SessionEvent {
    SessionEvent::PromptDeferred {
        prompt_id: prompt_id.to_string(),
    }
}

fn echo(text: &str) -> String {
    update(
        json!({"sessionUpdate": "user_message_chunk", "content": {"type": "text", "text": text}}),
    )
}

const SUM: &str = "What is 2 + 3?";

/// A session where A (id 4) was written during the turn and B is still kept, `TurnStarted` read.
async fn one_written_one_kept(fake: &Fake) -> Box<dyn LiveSession> {
    let mut live = started(fake).await;
    live.prompt(&Prompt::from(GO)).await.unwrap();
    assert_eq!(live.next_event().await, Some(SessionEvent::TurnStarted {}));
    live.add_prompt("a", &Prompt::from(A)).await.unwrap();
    live.add_prompt("b", &Prompt::from(B)).await.unwrap();
    live
}

/// A session where A was deferred by an interrupt; the next request has the id 5.
async fn one_deferred(rules: Vec<(String, Vec<String>)>) -> (Fake, PathBuf, Box<dyn LiveSession>) {
    let fake = Fake::new();
    let mut all = vec![on("session/cancel", vec![stopped(4, "cancelled")])];
    all.extend(rules);
    let cli = fake.agy(all);
    let mut live = started(&fake).await;
    live.prompt(&Prompt::from(GO)).await.unwrap();
    live.add_prompt("a", &Prompt::from(A)).await.unwrap();
    assert_eq!(live.interrupt().await.unwrap().await, Ok(Ok(())));
    assert_eq!(
        turn(&mut live).await,
        vec![
            SessionEvent::TurnStarted {},
            deferred("a"),
            SessionEvent::TurnEnded(TurnEnd::Interrupted),
        ]
    );
    (fake, cli, live)
}

/// The recording where three prompts are given while a command runs, then the turn is stopped,
/// with a fourth still kept; `SUM` is answered with `next`.
async fn three_deferred(next: Vec<String>, more: Vec<String>) -> (Fake, Box<dyn LiveSession>) {
    let fake = Fake::new();
    let mut cancelled = vec![stopped(5, "end_turn")];
    cancelled.extend(fake.jsonl("add_stopped.jsonl"));
    let cli = fake.agy(vec![
        at(GO, fake.jsonl("add_running.jsonl")),
        at(A, vec![stopped(3, "end_turn")]),
        at(B, vec![stopped(4, "end_turn")]),
        on("session/cancel", cancelled),
        at(SUM, next),
        at("more", more),
    ]);
    let mut live = started(&fake).await;
    live.prompt(&Prompt::from(GO)).await.unwrap();
    until_call(&mut live).await;
    for (id, text) in [("a", A), ("b", B), ("c", C), ("d", "New message D")] {
        live.add_prompt(id, &Prompt::from(text)).await.unwrap();
    }
    quiet_until_sent(&mut live, &cli, C).await;
    assert_eq!(live.interrupt().await.unwrap().await, Ok(Ok(())));
    let events: Vec<SessionEvent> = turn(&mut live)
        .await
        .into_iter()
        .filter(|event| !matches!(event, SessionEvent::ToolResult { .. }))
        .collect();
    assert_eq!(
        events,
        vec![
            dropped("d", None),
            deferred("a"),
            deferred("b"),
            deferred("c"),
            SessionEvent::TurnEnded(TurnEnd::Interrupted),
        ]
    );
    no_event(&mut live).await;
    assert!(!sent_texts(&cli).contains(&"New message D".to_string()));
    (fake, live)
}

#[tokio::test]
async fn live_interrupt_defers_unread() {
    three_deferred(vec![], vec![]).await;
}

#[tokio::test]
async fn live_deferred_are_read_with_the_next_prompt() {
    let recorded = Fake::new().jsonl("add_after_stop.jsonl");
    let (others, rest) = recorded.split_at(2);
    let (_fake, mut live) = three_deferred(others.to_vec(), rest.to_vec()).await;
    live.prompt(&Prompt::from(SUM)).await.unwrap();
    assert_eq!(live.next_event().await, Some(SessionEvent::TurnStarted {}));
    // agy has repeated B and C, not yet this prompt.
    no_event(&mut live).await;
    let _more = live.set_mode("more").await.unwrap();
    assert_eq!(
        turn(&mut live).await,
        vec![
            taken("a", false),
            taken("b", false),
            taken("c", false),
            text(
                "step-7",
                "2 + 3 等於 5。已停止執行後續指令。\n\nAPPLE、BANANA、CHERRY"
            ),
            usage(15649, 1048576),
            SessionEvent::TurnEnded(TurnEnd::Done),
        ]
    );
}

#[tokio::test]
async fn live_deferred_without_an_echo() {
    let outputs = [
        (update(chunk("5", Some("step-7"))), text("step-7", "5")),
        (step_end(30), usage(30, 100)),
    ];
    for (line, event) in outputs {
        // The usage at the start of a turn is no output.
        let start = update(json!({"sessionUpdate": "usage_update", "used": 0, "size": 100}));
        let answer = vec![start, line, stopped(5, "end_turn")];
        let (_fake, _cli, mut live) = one_deferred(vec![at(SUM, answer)]).await;
        live.prompt(&Prompt::from(SUM)).await.unwrap();
        assert_eq!(
            turn(&mut live).await,
            vec![
                SessionEvent::TurnStarted {},
                usage(0, 100),
                taken("a", false),
                event,
                SessionEvent::TurnEnded(TurnEnd::Done),
            ]
        );
    }

    let (_fake, _cli, mut live) = one_deferred(vec![at(SUM, vec![stopped(5, "end_turn")])]).await;
    live.prompt(&Prompt::from(SUM)).await.unwrap();
    assert_eq!(
        turn(&mut live).await,
        vec![
            SessionEvent::TurnStarted {},
            taken("a", false),
            SessionEvent::TurnEnded(TurnEnd::Done),
        ]
    );
}

#[tokio::test]
async fn live_deferred_come_before_an_added_prompt() {
    // `/compact` does not read the deferred one.
    let (_fake, _cli, mut live) = one_deferred(vec![
        at("/compact", vec![stopped(5, "end_turn")]),
        at(B, vec![echo(B), stopped(6, "end_turn")]),
    ])
    .await;
    live.run_command(&compact(None)).await.unwrap();
    assert_eq!(
        turn(&mut live).await,
        vec![
            SessionEvent::TurnStarted {},
            compact_started(),
            compact_ended(true),
            SessionEvent::TurnEnded(TurnEnd::Done),
        ]
    );
    live.add_prompt("b", &Prompt::from(B)).await.unwrap();
    assert_eq!(
        turn(&mut live).await,
        vec![
            SessionEvent::TurnStarted {},
            taken("a", false),
            taken("b", false),
            SessionEvent::TurnEnded(TurnEnd::Done),
        ]
    );
}

#[tokio::test]
async fn live_a_prompt_agy_did_not_read_leaves_the_deferred() {
    let read = |id| at(SUM, vec![echo(SUM), stopped(id, "end_turn")]);
    let ends = [
        (
            refused(5, "busy"),
            dropped("b", Some("busy")),
            "busy",
            vec!["a"],
        ),
        (
            stopped(5, "max_tokens"),
            deferred("b"),
            "stopped: max_tokens",
            vec!["a", "b"],
        ),
    ];
    for (answer, told, error, left) in ends {
        let (_fake, _cli, mut live) = one_deferred(vec![at(B, vec![answer]), read(6)]).await;
        live.add_prompt("b", &Prompt::from(B)).await.unwrap();
        assert_eq!(
            turn(&mut live).await,
            vec![SessionEvent::TurnStarted {}, told, turn_error(error)]
        );
        live.prompt(&Prompt::from(SUM)).await.unwrap();
        let mut events = vec![SessionEvent::TurnStarted {}];
        events.extend(left.into_iter().map(|id| taken(id, false)));
        events.push(SessionEvent::TurnEnded(TurnEnd::Done));
        assert_eq!(turn(&mut live).await, events);
    }
}

#[tokio::test]
async fn live_interrupt_racing_the_end() {
    let fake = Fake::new();
    fake.agy(vec![on("session/cancel", vec![stopped(4, "end_turn")])]);
    let mut live = one_written_one_kept(&fake).await;
    assert_eq!(live.interrupt().await.unwrap().await, Ok(Ok(())));
    assert_eq!(
        turn(&mut live).await,
        vec![
            dropped("b", None),
            taken("a", true),
            SessionEvent::TurnEnded(TurnEnd::Done),
        ]
    );
}

#[tokio::test]
async fn live_a_failed_turn_defers_unread() {
    let fake = Fake::new();
    let cli = fake.agy(vec![
        at("fail", vec![stopped(4, "max_tokens")]),
        at(SUM, vec![echo(SUM), stopped(6, "end_turn")]),
    ]);
    let mut live = one_written_one_kept(&fake).await;
    let _fail = live.set_mode("fail").await.unwrap();
    assert_eq!(
        turn(&mut live).await,
        vec![
            deferred("a"),
            dropped("b", None),
            turn_error("stopped: max_tokens"),
        ]
    );
    live.prompt(&Prompt::from(SUM)).await.unwrap();
    assert_eq!(
        turn(&mut live).await,
        vec![
            SessionEvent::TurnStarted {},
            taken("a", false),
            SessionEvent::TurnEnded(TurnEnd::Done),
        ]
    );
    assert_eq!(sent_texts(&cli), [GO, A, "fail", SUM]);
}

#[tokio::test]
async fn live_the_end_defers_unread() {
    for closed in [true, false] {
        let fake = Fake::new();
        fake.agy_with(CliScript {
            replies: fake.rules(vec![]),
            exits: vec![("die".to_string(), 0)],
            ..CliScript::default()
        });
        let mut live = one_written_one_kept(&fake).await;
        if closed {
            live.close().await;
        } else {
            let _die = live.set_mode("die").await.unwrap();
        }
        let mut events = Vec::new();
        while let Some(event) = live.next_event().await {
            events.push(event);
        }
        assert_eq!(
            events,
            vec![
                deferred("a"),
                dropped("b", None),
                SessionEvent::Exited { reason: None },
            ]
        );
        assert_eq!(live.next_event().await, None);
    }
}

#[tokio::test]
async fn live_pictures_go_before_the_text() {
    let fake = Fake::new();
    let cli = fake.agy(vec![]);
    let mut live = started(&fake).await;
    // The second while the first turn runs, with nothing typed.
    let prompts = [with_two_pictures("what is this"), with_two_pictures("")];
    live.prompt(&prompts[0]).await.unwrap();
    live.add_prompt("p2", &prompts[1]).await.unwrap();
    for (id, prompt) in (3..).zip(&prompts) {
        let sent = wait_sent(&cli, |line| line["id"] == id).await;
        assert_eq!(sent["method"], "session/prompt");
        assert_eq!(
            sent["params"],
            json!({"sessionId": ID, "prompt": [
                {"type": "image", "data": "AAAA", "mimeType": "image/png"},
                {"type": "image", "data": "BBBB", "mimeType": "image/jpeg"},
                {"type": "text", "text": prompt.text},
            ]})
        );
    }
}

#[tokio::test]
async fn live_a_prompt_kept_back_keeps_its_pictures() {
    let fake = Fake::new();
    let cli = fake.agy(vec![at(GO, vec![]), at(B, vec![stopped(3, "end_turn")])]);
    let mut live = started(&fake).await;
    live.prompt(&Prompt::from(GO)).await.unwrap();
    live.add_prompt("a", &Prompt::from(A)).await.unwrap();
    // Two are unanswered: this one waits.
    live.add_prompt("b", &with_two_pictures("later"))
        .await
        .unwrap();
    let _go_on = live.set_mode(B).await.unwrap();
    let sent = async {
        loop {
            live.next_event().await;
        }
    };
    tokio::select! {
        () = sent => {}
        sent = wait_sent(&cli, |line| line["params"]["prompt"][2].is_object()) => {
            assert_eq!(sent["params"]["prompt"][1]["data"], "BBBB");
        }
    }
}

#[tokio::test]
async fn live_deferred_are_read_with_a_prompt_with_pictures() {
    // agy repeats the text as it got it, the lines of the pictures included.
    let prompt = with_two_pictures(SUM);
    let echo = |text: &str| {
        update(json!({"sessionUpdate": "user_message_chunk",
                      "content": {"type": "text", "text": text}}))
    };
    for (lines, read) in [
        (vec![echo(A), echo(SUM)], false),
        (vec![echo(A), echo(&prompt.text)], true),
    ] {
        let (_fake, _cli, mut live) = one_deferred(vec![at(SUM, lines)]).await;
        live.prompt(&prompt).await.unwrap();
        assert_eq!(next_soon(&mut live).await, SessionEvent::TurnStarted {});
        if read {
            assert_eq!(next_soon(&mut live).await, taken("a", false));
        } else {
            no_event(&mut live).await;
        }
    }
}

#[tokio::test]
async fn live_a_title_never_shows_the_line_of_a_picture() {
    let fake = Fake::new();
    let title = |t: &str| update(json!({"sessionUpdate": "session_info_update", "title": t}));
    let line = picture_line("01");
    fake.agy(vec![on(
        "session/prompt",
        vec![
            title(&format!("What is this? {line}")),
            title("What is this?"),
            title(&line),
        ],
    )]);
    let mut live = started(&fake).await;
    live.prompt(&Prompt::from("hi")).await.unwrap();
    assert_eq!(next_soon(&mut live).await, SessionEvent::TurnStarted {});
    for want in ["What is this?", "Picture"] {
        assert_eq!(
            next_soon(&mut live).await,
            SessionEvent::Title {
                title: want.to_string(),
                by_user: false,
            }
        );
    }
}

/// `jenkins` on and `jira` off, with the folders for both prepared.
fn switched(fake: &Fake) -> PluginSwitches {
    let plugins = plugin_switches(&fake.home.join("hub/plugins/projects"));
    std::fs::create_dir_all(on_folder(&plugins).join(".agents/plugins/jenkins")).unwrap();
    let agents = off_folder(&plugins).join(".agents");
    std::fs::create_dir_all(&agents).unwrap();
    std::fs::write(agents.join("plugins.json"), r#"{"exclude":["jira"]}"#).unwrap();
    plugins
}

fn on_folder(plugins: &PluginSwitches) -> PathBuf {
    plugins.folders.join("on").join("jenkins")
}

fn off_folder(plugins: &PluginSwitches) -> PathBuf {
    plugins.folders.join("off").join("jira")
}

/// `plugins` with only the switch that is `on`.
fn only(plugins: &PluginSwitches, on: bool) -> PluginSwitches {
    let mut plugins = plugins.clone();
    plugins.switches.retain(|_, is_on| *is_on == on);
    plugins
}

/// `initialize` of an agy that takes no `additionalDirectories`.
fn init_without_folders(fake: &Fake) -> Value {
    let mut init = capable_init(fake);
    init["agentCapabilities"]["sessionCapabilities"]
        .as_object_mut()
        .unwrap()
        .remove("additionalDirectories");
    init
}

/// The params of the `session/new` or `session/load` sent by a start with `plugins`, or why it
/// failed.
async fn switched_params(
    fake: &Fake,
    init: &Value,
    resume: Option<&str>,
    agent_mcp: Option<AgentMcpSpec>,
    plugins: &PluginSwitches,
) -> Result<Value, DriverError> {
    let cli = fake.agy(vec![init_rule(&init.to_string())]);
    let started = fake
        .start_switched(resume, agent_mcp, Some(plugins.clone()))
        .await;
    let sent = recorded(&cli);
    if let Err(e) = started {
        assert!(
            sent.iter().all(|line| line["method"] == "initialize"),
            "{sent:?}"
        );
        assert_gone(&[read_recording(&cli).unwrap().pid]).await;
        return Err(e);
    }
    let method = match resume {
        None => "session/new",
        Some(_) => "session/load",
    };
    Ok(request(&sent, method)["params"].clone())
}

#[tokio::test]
async fn live_switches_plugins_with_folders() {
    for resume in [None, Some(ID)] {
        let fake = Fake::new();
        let plugins = switched(&fake);
        let mcp = agent_mcp(&fake.home.join("hub"));
        let init = capable_init(&fake);
        let params = switched_params(&fake, &init, resume, Some(mcp.clone()), &plugins)
            .await
            .unwrap();
        assert_eq!(
            params["additionalDirectories"],
            json!([mcp.extra_dirs[0], on_folder(&plugins), off_folder(&plugins)])
        );
        assert_eq!(params["mcpServers"], mcp_servers(&mcp));
    }
}

#[tokio::test]
async fn live_switches_plugins_without_the_mount() {
    let fake = Fake::new();
    let plugins = switched(&fake);
    let mcp = agent_mcp(&fake.home.join("hub"));
    let capable = capable_init(&fake);
    let mut no_http = capable.clone();
    no_http["agentCapabilities"]["mcpCapabilities"]["http"] = json!(false);
    for (init, mcp, resume) in [
        (&capable, None, None),
        (&capable, None, Some(ID)),
        (&no_http, Some(mcp), None),
    ] {
        let params = switched_params(&fake, init, resume, mcp, &plugins)
            .await
            .unwrap();
        assert_eq!(
            params["additionalDirectories"],
            json!([on_folder(&plugins), off_folder(&plugins)])
        );
        assert_eq!(params["mcpServers"], json!([]));
    }
}

#[tokio::test]
async fn live_no_switches_add_no_folders() {
    let fake = Fake::new();
    let mut plugins = switched(&fake);
    plugins.switches.clear();
    let params = switched_params(&fake, &capable_init(&fake), None, None, &plugins)
        .await
        .unwrap();
    assert_eq!(params, json!({"cwd": fake.cwd(), "mcpServers": []}));
}

#[tokio::test]
async fn live_cannot_turn_a_plugin_off() {
    for resume in [None, Some(ID)] {
        let fake = Fake::new();
        let plugins = switched(&fake);
        let why = |result: Result<Value, DriverError>| match result {
            Err(DriverError::Plugins(why)) => why,
            other => panic!("{other:?}"),
        };
        let old = init_without_folders(&fake);
        assert_eq!(
            why(switched_params(&fake, &old, resume, None, &plugins).await),
            "jira can't be turned off: \
             this version of Antigravity CLI can't switch plugins for one project"
        );

        // The folder without the file that turns the plugin off, then no folder.
        let missing = "jira can't be turned off: the Hub's folder for it is missing";
        let capable = capable_init(&fake);
        for gone in [off_folder(&plugins).join(".agents"), off_folder(&plugins)] {
            std::fs::remove_dir_all(gone).unwrap();
            let result = switched_params(&fake, &capable, resume, None, &plugins).await;
            assert_eq!(why(result), missing);
        }
    }
}

#[tokio::test]
async fn live_skips_a_plugin_it_cannot_turn_on() {
    let fake = Fake::new();
    let plugins = switched(&fake);
    let on = only(&plugins, true);
    let old = init_without_folders(&fake);
    let params = switched_params(&fake, &old, None, None, &on).await.unwrap();
    assert_eq!(params, json!({"cwd": fake.cwd(), "mcpServers": []}));

    std::fs::remove_dir_all(on_folder(&plugins)).unwrap();
    let capable = capable_init(&fake);
    let params = switched_params(&fake, &capable, None, None, &plugins)
        .await
        .unwrap();
    assert_eq!(
        params["additionalDirectories"],
        json!([off_folder(&plugins)])
    );
}

#[tokio::test]
async fn live_leaves_other_plugins_alone() {
    let marker = |hub: &str| {
        let marker = Marker {
            plugin: "x".into(),
            marketplace: "01JMARKET".into(),
            marketplace_name: "qa".into(),
            commit: "0a1b2c3".into(),
            packed_at: "2026-12-24T16:18:28Z".into(),
            hub: hub.into(),
            content: None,
        };
        serde_json::to_string(&marker).unwrap()
    };
    for (content, ours) in [
        (None, false),
        (Some(marker("01JANOTHERHUB")), false),
        (Some(marker("01JHUB")), true),
        (Some("not a marker".to_string()), true),
    ] {
        let fake = Fake::new();
        let plugins = switched(&fake);
        for name in ["jenkins", "jira"] {
            let installed = fake.home.join(".gemini/config/plugins").join(name);
            std::fs::create_dir_all(&installed).unwrap();
            if let Some(content) = &content {
                std::fs::write(installed.join(MARKER_FILE), content).unwrap();
            }
        }
        let init = capable_init(&fake);
        for (on, folder) in [(true, on_folder(&plugins)), (false, off_folder(&plugins))] {
            let one = only(&plugins, on);
            let params = switched_params(&fake, &init, None, None, &one)
                .await
                .unwrap();
            let want = if ours { json!([folder]) } else { Value::Null };
            assert_eq!(params["additionalDirectories"], want, "{content:?} {on}");
        }
        if !ours {
            // Nothing to turn off, so nothing is missing.
            std::fs::remove_dir_all(off_folder(&plugins)).unwrap();
            let off = only(&plugins, false);
            switched_params(&fake, &init, None, None, &off)
                .await
                .unwrap();
        }
    }
}

#[tokio::test]
async fn live_plugins_leave_the_project_alone() {
    let fake = Fake::new();
    let plugins = switched(&fake);
    write_project_settings(&fake.work);
    let before = tree(&fake.work);
    let init = capable_init(&fake);
    switched_params(&fake, &init, None, None, &plugins)
        .await
        .unwrap();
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
    let cli = fake.agy(Vec::new());
    for resume in [None, Some(ID)] {
        let spec = StartSpec {
            cwd: fake.work.clone(),
            resume: resume.map(str::to_string),
            agent_mcp: None,
            plugins: None,
            variables: variables(),
        };
        let live = fake.start_spec(spec).await;
        let recording = read_recording(&cli).unwrap();
        drop(live.unwrap());
        assert_given(&recording.env);
        // Others can read a command line.
        assert!(!recording.args.concat().contains("fake"));
    }
}

#[tokio::test]
async fn live_team_calls() {
    // The second picture call of `turn_picture.jsonl` and its end, for other tools.
    let lines = Fake::new().jsonl("turn_picture.jsonl");
    let id = "call_16205888105525964463";
    let recorded: Vec<Value> = lines
        .iter()
        .map(|line| serde_json::from_str(line).unwrap())
        .filter(|line: &Value| line["params"]["update"]["toolCallId"] == id)
        .collect();
    assert_eq!(recorded.len(), 2);
    let of = |id: &str, server: &str, tool: &str, arguments: &Value| -> Vec<String> {
        let input = json!({"Arguments": arguments, "ServerName": server, "ToolName": tool});
        let mut lines = recorded.clone();
        for line in &mut lines {
            let update = &mut line["params"]["update"];
            assert_eq!(update["kind"], "execute");
            update["toolCallId"] = json!(id);
            update["title"] = json!(format!("MCP Tool {tool}"));
            update["rawInput"] = input.clone();
            update["args"] = input.clone();
        }
        lines.iter().map(Value::to_string).collect()
    };
    let other = json!({"worker": "01MB"});
    let long = json!({"worker": "01MB", "note": "a".repeat(60 * 1024)});
    let mut sent = Vec::new();
    for (tool, arguments) in team_calls() {
        sent.extend(of(tool, "alweice-hub", tool, &arguments));
    }
    for (server, tool) in NOT_TEAM_CALLS {
        sent.extend(of(&format!("{server} {tool}"), server, tool, &other));
    }
    sent.extend(of("long", "alweice-hub", "ask_user", &long));
    sent.push(lines.last().unwrap().clone());
    let fake = Fake::new();
    fake.agy(vec![on("session/prompt", sent)]);
    let mut live = started(&fake).await;
    live.prompt(&Prompt::from("hi")).await.unwrap();
    let events = turn(&mut live).await;

    for (tool, arguments) in team_calls() {
        assert_team_card(&picture_card_events(&events, tool), tool, &arguments);
    }
    for (server, tool) in NOT_TEAM_CALLS {
        let title = format!("MCP Tool {tool}");
        let card = picture_card_events(&events, &format!("{server} {tool}"));
        let [
            SessionEvent::ToolCall {
                title: called,
                kind: Some(ToolKind::Execute),
                target,
                input,
                ..
            },
            SessionEvent::ToolResult {
                kind: Some(ToolKind::Execute),
                ..
            },
        ] = &card[..]
        else {
            panic!("{card:?}");
        };
        assert_eq!((called, target.as_ref()), (&title, Some(&title)));
        let raw = json!({"Arguments": other, "ServerName": server, "ToolName": tool});
        assert_eq!(*input, hub_agent_base::session::input_json(&raw));
    }
    let cut = picture_card_events(&events, "long");
    let SessionEvent::ToolCall {
        input: Some(input),
        truncated: true,
        ..
    } = &cut[0]
    else {
        panic!("{cut:?}");
    };
    let input: Value = serde_json::from_str(input).unwrap();
    assert_eq!(input["worker"], "01MB");
}
