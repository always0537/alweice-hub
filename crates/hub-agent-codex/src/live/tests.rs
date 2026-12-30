//! The running Codex conversation against a fake `codex` (`write_recording_cli`), its answers
//! cut from what Codex 0.149.1 and 0.180.0 printed (`tests/fixtures/codex/live/`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hub_agent_base::adapters::testing::{
    plugin_switches, tree, with_two_pictures, write_project_settings,
};
use hub_agent_base::session::{
    AgentCtx, AgentMcpSpec, Answer, BackgroundItem, BackgroundKind, Choice, DriverError,
    HubCommand, Item, LiveSession, PluginSwitches, Prompt, Reply, Request, RequestOutcome,
    SessionEvent, StartSpec, TodoOp, ToolKind, TurnEnd, Variables, fold,
};
use hub_agent_base::{AgentEnv, AgentKind};
use hub_platform::testing::{CliScript, read_recording, write_failing_cli, write_recording_cli};
use serde_json::{Value, json};
use tempfile::TempDir;

use super::super::tests::saved_conversation;
use super::super::{Codex, items};
use super::{COMPACTION, thread_params};

/// The main conversation's thread id in every fixture.
const ID: &str = "01a27250-adad-7470-b315-78e2f547426a";

/// A temporary folder with a home folder, an empty `bin/` that is the whole PATH, a working
/// folder, and a folder outside it.
struct Fake {
    _dir: TempDir,
    root: PathBuf,
    home: PathBuf,
    bin: PathBuf,
    work: PathBuf,
}

impl Fake {
    fn new() -> Fake {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let home = root.join("home");
        let bin = root.join("bin");
        let work = root.join("work");
        for d in [&home, &bin, &work] {
            std::fs::create_dir_all(d).unwrap();
        }
        Fake {
            _dir: dir,
            root,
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

    fn cwd(&self) -> String {
        self.work.to_string_lossy().into_owned()
    }

    /// The file outside the working folder that `__OUTSIDE_FILE__` stands for.
    fn outside_file(&self) -> PathBuf {
        self.root.join("outside").join("note.txt")
    }

    /// A fixture of `tests/fixtures/codex/live/` with its placeholders filled in.
    fn fixture(&self, name: &str) -> String {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/codex/live")
            .join(name);
        let text = std::fs::read_to_string(path).unwrap();
        let in_json = |path: &Path| {
            let quoted = serde_json::to_string(&path.to_string_lossy()).unwrap();
            quoted[1..quoted.len() - 1].to_string()
        };
        text.replace("__OUTSIDE_FILE__", &in_json(&self.outside_file()))
            .replace("__CWD__", &in_json(&self.work))
    }

    fn json(&self, name: &str) -> Value {
        serde_json::from_str(&self.fixture(name)).unwrap()
    }

    /// The lines of a `.jsonl` fixture.
    fn jsonl(&self, name: &str) -> Vec<String> {
        self.fixture(name).lines().map(str::to_string).collect()
    }

    /// `rules` (the first rule whose text is in the line read wins), then the ones answering
    /// the start as Codex on `platform_os` does.
    fn rules(&self, rules: Vec<(String, Vec<String>)>, platform_os: &str) -> CliScript {
        let mut init = initialize_result();
        init["platformOs"] = json!(platform_os);
        let defaults = vec![
            // With its quotes and colon, so the `initialized` notification does not match.
            (r#""method":"initialize""#.to_string(), vec![reply(&init)]),
            on("thread/start", vec![reply(&self.json("thread_start.json"))]),
            on(
                "thread/resume",
                vec![reply(&self.json("thread_resume.json"))],
            ),
            on("thread/items/list", vec![reply(&saved_conversation().0)]),
            on("model/list", vec![reply(&self.json("model_list.json"))]),
            on(
                "windowsSandbox/readiness",
                vec![reply(&json!({"status": "ready"}))],
            ),
        ];
        // A rule given replaces the default with the same text: the fake takes each text once.
        let mut all = rules;
        for rule in defaults {
            if !all.iter().any(|(text, _)| *text == rule.0) {
                all.push(rule);
            }
        }
        CliScript {
            replies: all,
            ..CliScript::default()
        }
    }

    /// Puts a fake `codex` (on Linux, as Codex reports it) in `bin/` answering by `rules` after
    /// the start.
    fn codex(&self, rules: Vec<(String, Vec<String>)>) -> PathBuf {
        self.codex_with(self.rules(rules, "linux"))
    }

    fn codex_with(&self, script: CliScript) -> PathBuf {
        write_recording_cli(&self.bin, Codex.executable(), &script).unwrap()
    }

    async fn start(&self, resume: Option<&str>) -> Result<Box<dyn LiveSession>, DriverError> {
        self.start_with(resume, None).await
    }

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
        Codex.sessions().start(ctx, spec).await
    }

    /// The Hub's MCP endpoint with one draft folder and `render_html` allowed.
    fn agent_mcp(&self) -> AgentMcpSpec {
        AgentMcpSpec {
            mcp_url: "http://127.0.0.1:7801/mcp".to_string(),
            key: "k1".to_string(),
            guide_text: "G".to_string(),
            guide_file: self.root.join("guide.md"),
            extra_dirs: vec![self.drafts()],
            auto_allow: vec!["render_html".to_string()],
            allow_all: true,
        }
    }

    fn drafts(&self) -> PathBuf {
        self.root.join("drafts")
    }
}

/// The result of `initialize` Codex 0.149.1 gave (on Windows).
fn initialize_result() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/codex/initialize.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// A rule answering lines that hold `"<method>"`.
fn on(method: &str, out: Vec<String>) -> (String, Vec<String>) {
    (format!("\"{method}\""), out)
}

/// A response to the line read, without `jsonrpc` as Codex writes it.
fn reply(result: &Value) -> String {
    format!(r#"{{"id":{{{{id}}}},"result":{result}}}"#)
}

/// An error response to the line read.
fn error_reply(code: i64, message: &str) -> String {
    format!(r#"{{"id":{{{{id}}}},"error":{{"code":{code},"message":"{message}"}}}}"#)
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

/// The methods of the lines the fake read, in order (`""` for a response).
fn methods(sent: &[Value]) -> Vec<&str> {
    sent.iter()
        .map(|line| line["method"].as_str().unwrap_or_default())
        .collect()
}

/// The request with `method` the fake read.
fn request<'a>(sent: &'a [Value], method: &str) -> &'a Value {
    sent.iter()
        .find(|line| line["method"] == method)
        .unwrap_or_else(|| panic!("no {method} in {sent:?}"))
}

/// Waits (up to 5 seconds) until the fake has read a line that `found` accepts; returns it.
async fn wait_sent(cli: &Path, found: impl Fn(&Value) -> bool) -> Value {
    let started = Instant::now();
    loop {
        if let Ok(recording) = read_recording(cli)
            && let Some(line) = recording
                .stdin
                .iter()
                .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                .find(|line| found(line))
        {
            return line;
        }
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "not sent: {:?}",
            read_recording(cli).map(|r| r.stdin)
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Waits (up to 5 seconds) until the process `pid` is gone.
fn assert_gone(pid: u32) {
    let platform = hub_platform::native();
    let deadline = Instant::now() + Duration::from_secs(5);
    while platform.is_alive(pid) {
        assert!(Instant::now() < deadline, "pid {pid} is still alive");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn ready() -> SessionEvent {
    let choice = |id: &str, name: &str| Choice {
        id: id.to_string(),
        name: name.to_string(),
    };
    SessionEvent::Ready {
        agent_session_id: ID.to_string(),
        models: vec![
            choice("gpt-5.6-luna", "GPT-5.6-Luna"),
            choice("gpt-5.6-sol", "gpt-5.6-sol"),
        ],
        model: Some("gpt-5.6-sol".to_string()),
        modes: vec![
            choice("read-only", "Read Only"),
            choice("auto", "Default"),
            choice("full-access", "Full Access"),
        ],
        mode: Some("auto".to_string()),
        // The model in use is not in `model/list`.
        efforts: vec![],
        effort: None,
    }
}

/// The `thread/start` params without the Hub's MCP endpoint.
fn plain_thread_params(fake: &Fake) -> Value {
    json!({
        "cwd": fake.cwd(),
        "approvalPolicy": "on-request",
        "sandbox": "workspace-write",
        "approvalsReviewer": "user",
        "config": {"model_reasoning_summary": "detailed"},
    })
}

/// A conversation started on a fake answering by `rules`, past its `Ready`.
async fn started(
    fake: &Fake,
    rules: Vec<(String, Vec<String>)>,
) -> (Box<dyn LiveSession>, PathBuf) {
    let cli = fake.codex(rules);
    let mut live = fake.start(None).await.unwrap();
    assert_eq!(live.next_event().await, Some(ready()));
    (live, cli)
}

#[tokio::test]
async fn live_start_new() {
    let fake = Fake::new();
    let (live, cli) = started(&fake, vec![]).await;
    assert_eq!(live.agent_session_id(), ID);

    let sent = sent(&cli);
    assert_eq!(
        methods(&sent),
        vec!["initialize", "initialized", "thread/start", "model/list"]
    );
    assert_eq!(
        request(&sent, "thread/start")["params"],
        plain_thread_params(&fake)
    );
    assert_eq!(request(&sent, "model/list")["params"], json!({}));
}

/// What the agent gets of the Hub's MCP server is not for its environment, which every program it
/// runs can read.
#[tokio::test]
async fn live_start_env_has_no_agent_mcp() {
    let fake = Fake::new();
    let cli = fake.codex(vec![]);
    let live = fake.start(None).await.unwrap();
    let without = read_recording(&cli).unwrap().env;
    drop(live);
    let mcp = AgentMcpSpec {
        key: format!("9f2c{}", "0".repeat(60)),
        ..fake.agent_mcp()
    };
    let live = fake.start_with(None, Some(mcp.clone())).await.unwrap();
    let with = read_recording(&cli).unwrap().env;
    drop(live);
    assert_eq!(with, without);
    let of_mcp = |value: &&String| value.contains(&mcp.key) || value.contains(&mcp.mcp_url);
    assert_eq!(with.values().find(of_mcp), None);
}

#[tokio::test]
async fn live_start_mounts_the_hub() {
    let fake = Fake::new();
    let cli = fake.codex(vec![]);
    let mut live = fake.start_with(None, Some(fake.agent_mcp())).await.unwrap();
    assert_eq!(live.next_event().await, Some(ready()));

    let mut expected = plain_thread_params(&fake);
    expected["developerInstructions"] = json!("G");
    expected["config"]["mcp_servers"] = json!({
        "alweice-hub": {
            "url": "http://127.0.0.1:7801/mcp",
            "http_headers": {"Authorization": "Bearer k1"},
            "tool_timeout_sec": 604_800,
            "default_tools_approval_mode": "approve",
        }
    });
    expected["config"]["sandbox_workspace_write"] =
        json!({"writable_roots": [fake.drafts().to_string_lossy()]});
    let recording = read_recording(&cli).unwrap();
    let sent = sent(&cli);
    assert_eq!(request(&sent, "thread/start")["params"], expected);
    // The key goes only through stdin.
    assert_eq!(recording.args, vec!["app-server"]);
}

#[test]
fn only_some_tools_need_no_question() {
    let fake = Fake::new();
    let mcp = AgentMcpSpec {
        auto_allow: vec!["a".to_string(), "b".to_string()],
        allow_all: false,
        ..fake.agent_mcp()
    };
    let params = thread_params(&fake.work, Some(&mcp), None);
    let approve = json!({"approval_mode": "approve"});
    assert_eq!(
        params["config"]["mcp_servers"]["alweice-hub"],
        json!({
            "url": "http://127.0.0.1:7801/mcp",
            "http_headers": {"Authorization": "Bearer k1"},
            "tool_timeout_sec": 604_800,
            "default_tools_approval_mode": "prompt",
            "tools": {"a": approve, "b": approve},
        })
    );
}

#[tokio::test]
async fn live_start_checks_the_sandbox() {
    let fake = Fake::new();
    let cli = fake.codex_with(fake.rules(vec![], "windows"));
    let mut live = fake.start(None).await.unwrap();
    assert_eq!(live.next_event().await, Some(ready()));

    let sent = sent(&cli);
    assert_eq!(
        methods(&sent),
        vec![
            "initialize",
            "initialized",
            "windowsSandbox/readiness",
            "thread/start",
            "model/list"
        ]
    );
    let readiness = request(&sent, "windowsSandbox/readiness");
    assert_eq!(readiness.get("params"), Some(&Value::Null));
}

#[tokio::test]
async fn live_start_refuses_an_unset_sandbox() {
    for status in ["notConfigured", "updateRequired"] {
        let fake = Fake::new();
        let rules = vec![on(
            "windowsSandbox/readiness",
            vec![reply(&json!({"status": status}))],
        )];
        let cli = fake.codex_with(fake.rules(rules, "windows"));
        let result = fake.start(None).await;
        assert_eq!(
            result.err(),
            Some(DriverError::Rejected(format!(
                "Codex's Windows sandbox is not set up ({status}). Run codex in a terminal to \
                 set it up, then try again."
            )))
        );
        let recording = read_recording(&cli).unwrap();
        assert!(!methods(&sent(&cli)).contains(&"thread/start"), "{status}");
        assert_gone(recording.pid);
    }
}

#[tokio::test]
async fn live_resume_sends_history_first() {
    let fake = Fake::new();
    let cli = fake.codex(vec![]);
    let mut live = fake.start(Some(ID)).await.unwrap();

    assert_eq!(
        live.next_event().await,
        Some(SessionEvent::History {
            items: saved_conversation().1
        })
    );
    assert_eq!(live.next_event().await, Some(ready()));
    let sent = sent(&cli);
    assert_eq!(
        methods(&sent),
        vec![
            "initialize",
            "initialized",
            "thread/resume",
            "thread/items/list",
            "model/list"
        ]
    );
    let mut expected = plain_thread_params(&fake);
    expected["threadId"] = json!(ID);
    assert_eq!(request(&sent, "thread/resume")["params"], expected);
}

#[tokio::test]
async fn live_resume_without_history_fails() {
    let empty = json!({"data": [], "nextCursor": null});
    let cases = [
        ("legacy", None, DriverError::HistoryMissing),
        (
            "paginated",
            Some(error_reply(-32603, "no items")),
            DriverError::Rejected("no items".to_string()),
        ),
        (
            "paginated",
            Some(reply(&empty)),
            DriverError::HistoryMissing,
        ),
    ];
    for (mode, listed, expected) in cases {
        let fake = Fake::new();
        // Changed by hand: the history mode.
        let mut resumed = fake.json("thread_resume.json");
        resumed["thread"]["historyMode"] = json!(mode);
        let mut rules = vec![on("thread/resume", vec![reply(&resumed)])];
        rules.extend(listed.map(|line| on("thread/items/list", vec![line])));
        let cli = fake.codex(rules);

        assert_eq!(fake.start(Some(ID)).await.err(), Some(expected), "{mode}");
        assert_gone(read_recording(&cli).unwrap().pid);
        let sent = sent(&cli);
        assert!(methods(&sent).contains(&"thread/resume"), "{sent:?}");
        assert!(!methods(&sent).contains(&"model/list"), "{sent:?}");
    }
}

#[tokio::test]
async fn live_start_errors() {
    let fake = Fake::new();
    fake.codex(vec![on("thread/start", vec![error_reply(-32600, "bad")])]);
    assert_eq!(
        fake.start(None).await.err(),
        Some(DriverError::Rejected("bad".to_string()))
    );

    let fake = Fake::new();
    let cli = fake.codex(vec![]);
    assert_eq!(
        fake.start(Some("not-a-uuid")).await.err(),
        Some(DriverError::HistoryMissing)
    );
    assert!(read_recording(&cli).is_err(), "codex was started");

    let fake = Fake::new();
    assert_eq!(fake.start(None).await.err(), Some(DriverError::CliNotFound));

    let fake = Fake::new();
    write_failing_cli(&fake.bin, Codex.executable(), "boom", 1).unwrap();
    assert_eq!(
        fake.start(None).await.err(),
        Some(DriverError::Spawn("exit code 1: boom".to_string()))
    );
}

#[tokio::test]
async fn live_exit_is_the_last_event() {
    for (code, reason) in [(3, Some("exit code 3: bad".to_string())), (0, None)] {
        let fake = Fake::new();
        let mut script = fake.rules(vec![], "linux");
        script.stderr = vec!["bad".to_string()];
        script.exit_code = code;
        fake.codex_with(script);
        let mut live = fake.start(None).await.unwrap();
        assert_eq!(live.next_event().await, Some(ready()));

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
async fn live_close_and_kill() {
    let fake = Fake::new();
    let (mut live, cli) = started(&fake, vec![]).await;
    live.kill();
    assert!(matches!(
        live.next_event().await,
        Some(SessionEvent::Exited { .. })
    ));
    assert_eq!(live.next_event().await, None);
    assert_gone(read_recording(&cli).unwrap().pid);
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

/// A notification line as Codex writes it.
fn note(method: &str, params: Value) -> String {
    json!({"method": method, "params": params}).to_string()
}

/// The response to `turn/start` and this thread's `turn/started` of turn `turn`.
fn turn_begins(turn: &str) -> Vec<String> {
    vec![
        reply(&json!({"turn": {"id": turn, "items": [], "status": "inProgress", "error": null}})),
        note(
            "turn/started",
            json!({"threadId": ID, "turn": {"id": turn, "status": "inProgress"}}),
        ),
    ]
}

/// This thread's `turn/completed` of turn `turn` with `status`.
fn turn_ends(turn: &str, status: &str) -> String {
    note(
        "turn/completed",
        json!({"threadId": ID, "turn": {"id": turn, "status": status, "error": null}}),
    )
}

/// A short form of an event, for comparing the order of a turn's events.
fn brief(event: &SessionEvent) -> String {
    match event {
        SessionEvent::TurnStarted {} => "turn_started".to_string(),
        SessionEvent::TurnEnded(end) => format!("turn_ended {end:?}"),
        SessionEvent::Text { message_id, delta } => format!("text {message_id} {delta}"),
        SessionEvent::Thinking { message_id, delta } => format!("thinking {message_id} {delta}"),
        SessionEvent::ToolCall {
            tool_call_id,
            title,
            ..
        } => format!("call {tool_call_id} {title}"),
        SessionEvent::ToolResult {
            tool_call_id, ok, ..
        } => format!("result {tool_call_id} {ok}"),
        SessionEvent::Usage { used, size } => format!("usage {used}/{size}"),
        SessionEvent::Quota { windows, .. } => format!(
            "quota {}",
            windows
                .iter()
                .map(|w| w.id.as_str())
                .collect::<Vec<_>>()
                .join(",")
        ),
        other => format!("{other:?}"),
    }
}

fn briefs(events: &[SessionEvent]) -> Vec<String> {
    events.iter().map(brief).collect()
}

/// The params of each line of `lines` that is the notification `method`.
fn notes_of(lines: &[String], method: &str) -> Vec<Value> {
    lines
        .iter()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|line| line["method"] == method)
        .map(|line| line["params"].clone())
        .collect()
}

#[tokio::test]
async fn live_next_event_survives_being_cancelled() {
    let fake = Fake::new();
    let pieces: Vec<String> = (0..200).map(|i| format!("d{i},")).collect();
    let mut lines = turn_begins("t1");
    lines.extend(pieces.iter().map(|piece| {
        note(
            "item/agentMessage/delta",
            json!({"threadId": ID, "turnId": "t1", "itemId": "m1", "delta": piece}),
        )
    }));
    lines.push(turn_ends("t1", "completed"));
    let (mut live, _cli) = started(&fake, vec![on("turn/start", lines)]).await;
    live.prompt(&Prompt::from("go")).await.unwrap();

    let mut events = Vec::new();
    for _ in 0..20 {
        tokio::select! {
            () = tokio::time::sleep(Duration::from_millis(1)) => {}
            event = live.next_event() => events.push(event.unwrap()),
        }
    }
    events.extend(turn(&mut live).await);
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

#[tokio::test]
async fn live_turn_maps_events() {
    let fake = Fake::new();
    let lines = fake.jsonl("turn_command_and_edit.jsonl");
    let (mut live, cli) = started(&fake, vec![on("turn/start", lines.clone())]).await;
    live.prompt(&Prompt::from("hi")).await.unwrap();
    let events = turn(&mut live).await;

    let sent = sent(&cli);
    assert_eq!(
        request(&sent, "turn/start")["params"],
        json!({"threadId": ID, "input": [{"type": "text", "text": "hi", "text_elements": []}]})
    );
    let first = "msg_0357dc0816d1e33e016b1f500fa9b087d0b940e88ed20451bd";
    let last = "msg_0357dc0816d1e33e016b1f502313f087d0a964b7054d1e2fbf";
    let deltas: Vec<String> = notes_of(&lines, "item/agentMessage/delta")
        .iter()
        .map(|p| p["delta"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(deltas.len(), 12);
    let usage: Vec<String> = notes_of(&lines, "thread/tokenUsage/updated")
        .iter()
        .map(|p| {
            format!(
                "usage {}/{}",
                p["tokenUsage"]["last"]["totalTokens"], p["tokenUsage"]["modelContextWindow"]
            )
        })
        .collect();
    assert_eq!(usage[0], "usage 15651/258400");
    let command = "exec-4aba3e64-a5c4-474a-ba90-1edcf3e08748";
    let edit = "exec-105601c0-d18d-425c-846f-066fde751ad4";
    let mut expected = vec!["turn_started".to_string()];
    expected.extend(deltas[..11].iter().map(|d| format!("text {first} {d}")));
    expected.extend([
        format!("call {command} Run echo hi"),
        format!("result {command} false"),
        usage[0].clone(),
        "quota 5h,7d".to_string(),
        format!("call {edit} Edit hello.txt"),
        format!("result {edit} true"),
        usage[1].clone(),
        "quota 5h,7d".to_string(),
        format!("text {last} done"),
        usage[2].clone(),
        "quota 5h,7d".to_string(),
        "turn_ended Done".to_string(),
    ]);
    assert_eq!(briefs(&events), expected);
}

#[tokio::test]
async fn live_reasoning_maps_to_thinking() {
    let fake = Fake::new();
    let lines = fake.jsonl("turn_reasoning.jsonl");
    let item = "rs_00942c1abd1796a6016b1f529a9f4487d0bcf927b685c0eb14";
    // Hand-written: empty pieces, and a part whose first piece is empty.
    let mut second = turn_begins("t2");
    for (index, delta) in [(0, ""), (0, "a"), (0, "b"), (1, ""), (1, "c")] {
        second.push(note(
            "item/reasoning/summaryTextDelta",
            json!({"threadId": ID, "turnId": "t2", "itemId": "rs_x", "delta": delta, "summaryIndex": index}),
        ));
    }
    second.push(turn_ends("t2", "completed"));
    let rules = vec![
        (r#""text":"second""#.to_string(), second),
        on("turn/start", lines.clone()),
    ];
    let (mut live, _cli) = started(&fake, rules).await;
    let thinking = |events: Vec<SessionEvent>| -> Vec<String> {
        events
            .iter()
            .map(brief)
            .filter(|b| b.starts_with("thinking"))
            .collect()
    };

    live.prompt(&Prompt::from("first")).await.unwrap();
    let deltas: Vec<String> = notes_of(&lines, "item/reasoning/summaryTextDelta")
        .iter()
        .map(|p| p["delta"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(deltas.len(), 3);
    assert_eq!(
        thinking(turn(&mut live).await),
        vec![
            format!("thinking {item} {}", deltas[0]),
            format!("thinking {item} \n{}", deltas[1]),
            format!("thinking {item} \n{}", deltas[2]),
        ]
    );

    live.prompt(&Prompt::from("second")).await.unwrap();
    assert_eq!(
        thinking(turn(&mut live).await),
        vec!["thinking rs_x a", "thinking rs_x b", "thinking rs_x \nc"]
    );
}

#[tokio::test]
async fn live_plan_updates_become_todos() {
    let fake = Fake::new();
    let lines = fake.jsonl("turn_plan.jsonl");
    let (mut live, _cli) = started(&fake, vec![on("turn/start", lines.clone())]).await;
    live.prompt(&Prompt::from("plan")).await.unwrap();
    let events = turn(&mut live).await;

    let updates = notes_of(&lines, "turn/plan/updated");
    assert_eq!(updates.len(), 4);
    let turn_id = "01a272c7-b72e-7540-869a-644ba561f507";
    let cards: Vec<&SessionEvent> = events
        .iter()
        .filter(|e| brief(e).contains(" plan-"))
        .collect();
    assert_eq!(cards.len(), 8);
    for (n, update) in updates.iter().enumerate() {
        let id = format!("plan-{turn_id}-{}", n + 1);
        let steps: Vec<(String, String)> = update["plan"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| {
                (
                    s["step"].as_str().unwrap().to_string(),
                    s["status"].as_str().unwrap().to_string(),
                )
            })
            .collect();
        let todos = items::todos(&steps);
        assert_eq!(todos.op, TodoOp::Replace);
        assert_eq!(todos.items.len(), 3);
        assert_eq!(
            cards[2 * n],
            &SessionEvent::ToolCall {
                tool_call_id: id.clone(),
                title: "Update to-dos".to_string(),
                kind: Some(ToolKind::Todos),
                target: None,
                input: None,
                diff: None,
                todos: Some(todos),
                picture: None,
                truncated: false,
            }
        );
        assert_eq!(cards[2 * n + 1], &SessionEvent::plain_tool_result(id, true));
    }
}

#[tokio::test]
async fn live_plan_item_is_text() {
    let fake = Fake::new();
    let mut lines = turn_begins("t1");
    lines.push(note(
        "item/completed",
        json!({"threadId": ID, "turnId": "t1", "item": {"type": "plan", "id": "t1-plan", "text": "# Plan\n1. a"}}),
    ));
    lines.push(turn_ends("t1", "completed"));
    let (mut live, _cli) = started(&fake, vec![on("turn/start", lines)]).await;
    live.prompt(&Prompt::from("plan")).await.unwrap();
    assert_eq!(
        turn(&mut live).await,
        vec![
            SessionEvent::TurnStarted {},
            SessionEvent::Text {
                message_id: "t1-plan".to_string(),
                delta: "# Plan\n1. a".to_string(),
            },
            SessionEvent::TurnEnded(TurnEnd::Done),
        ]
    );
}

#[tokio::test]
async fn live_name_updates_title() {
    let fake = Fake::new();
    let named = |thread: &str, name: &str| {
        note(
            "thread/name/updated",
            json!({"threadId": thread, "threadName": name}),
        )
    };
    let mut lines = turn_begins("t1");
    lines.extend([
        named(ID, "probe name loaded"),
        named(ID, "probe name loaded"),
        named(ID, ""),
        named("01a272b8-4c25-7690-a9c1-569d880dd472", "a child"),
        turn_ends("t1", "completed"),
    ]);
    let (mut live, _cli) = started(&fake, vec![on("turn/start", lines)]).await;
    live.prompt(&Prompt::from("x")).await.unwrap();
    assert_eq!(
        turn(&mut live).await,
        vec![
            SessionEvent::TurnStarted {},
            SessionEvent::Title {
                title: "probe name loaded".to_string(),
                by_user: true,
            },
            SessionEvent::TurnEnded(TurnEnd::Done),
        ]
    );
}

#[tokio::test]
async fn live_failed_turn() {
    let fake = Fake::new();
    let lines = fake.jsonl("turn_failed.jsonl");
    let completed = notes_of(&lines, "turn/completed");
    let message = completed[0]["turn"]["error"]["message"].as_str().unwrap();
    assert!(message.starts_with("unexpected status 401 Unauthorized: "));
    let (mut live, _cli) = started(&fake, vec![on("turn/start", lines.clone())]).await;
    live.prompt(&Prompt::from("x")).await.unwrap();
    assert_eq!(
        turn(&mut live).await,
        vec![
            SessionEvent::TurnStarted {},
            SessionEvent::TurnEnded(TurnEnd::Error {
                message: message.to_string()
            }),
        ]
    );
}

#[tokio::test]
async fn live_ignores_other_threads() {
    let fake = Fake::new();
    let lines = fake.jsonl("turn_subagent.jsonl");
    let (mut live, _cli) = started(&fake, vec![on("turn/start", lines.clone())]).await;
    live.prompt(&Prompt::from("x")).await.unwrap();
    let events = turn(&mut live).await;

    let main = "msg_08672fdb667ef2c9016b1f6a9772bc87d0bbf059a23c174786";
    let own_usage = notes_of(&lines, "thread/tokenUsage/updated")
        .iter()
        .filter(|p| p["threadId"] == ID)
        .count();
    let quotas = notes_of(&lines, "account/rateLimits/updated").len();
    assert_eq!((own_usage, quotas), (3, 4));
    let briefs = briefs(&events);
    let count = |prefix: &str| briefs.iter().filter(|b| b.starts_with(prefix)).count();
    assert_eq!(count("turn_started"), 1);
    assert_eq!(count("turn_ended"), 1);
    assert_eq!(count("usage"), own_usage);
    assert_eq!(count("quota"), quotas);
    let texts: Vec<&String> = briefs.iter().filter(|b| b.starts_with("text")).collect();
    assert_eq!(texts, vec![&format!("text {main} 4")]);
    let calls: Vec<&String> = briefs.iter().filter(|b| b.starts_with("call")).collect();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert!(
        calls[0].ends_with("Start subagent /root/compute_sum"),
        "{calls:?}"
    );
    assert!(calls[1].ends_with("Wait for subagents"), "{calls:?}");
}

#[tokio::test]
async fn live_finished_subagent_has_no_card() {
    let fake = Fake::new();
    let lines = fake.jsonl("turn_subagent_completed.jsonl");
    let (mut live, _cli) = started(&fake, vec![on("turn/start", lines)]).await;
    live.prompt(&Prompt::from("x")).await.unwrap();
    let events = turn(&mut live).await;

    let cards: Vec<(String, Option<bool>)> = fold(&events)
        .into_iter()
        .filter_map(|item| match item {
            Item::Tool { title, ok, .. } => Some((title, ok)),
            _ => None,
        })
        .collect();
    assert_eq!(
        cards,
        vec![
            ("Start subagent /root/pong".to_string(), Some(true)),
            ("Wait for subagents".to_string(), Some(true)),
        ]
    );
    // A result without its card folds to nothing, so the events are looked at too.
    let briefs = briefs(&events);
    assert!(
        !briefs.iter().any(|b| b.contains("subagent-completed-")),
        "{briefs:?}"
    );
    let left = background_of(&events);
    assert!(left.last().is_none_or(|items| items.is_empty()), "{left:?}");
}

#[tokio::test]
async fn live_search_gets_its_title() {
    let fake = Fake::new();
    let lines = fake.jsonl("turn_search.jsonl");
    let (mut live, _cli) = started(&fake, vec![on("turn/start", lines)]).await;
    live.prompt(&Prompt::from("x")).await.unwrap();
    let events = turn(&mut live).await;

    let query = "rust serde_json preserve_order feature";
    let cards: Vec<Item> = fold(&events)
        .into_iter()
        .filter(|item| matches!(item, Item::Tool { .. }))
        .collect();
    let [
        Item::Tool {
            title,
            target,
            kind,
            ok,
            ..
        },
    ] = cards.as_slice()
    else {
        panic!("{cards:?}");
    };
    assert_eq!(title, &format!("Search {query}"));
    assert_eq!(target.as_deref(), Some(query));
    assert_eq!((*kind, *ok), (Some(ToolKind::WebSearch), Some(true)));
}

#[tokio::test]
async fn live_turn_start_error_ends_the_turn() {
    let fake = Fake::new();
    let rules = vec![on("turn/start", vec![error_reply(-32600, "busy")])];
    let (mut live, _cli) = started(&fake, rules).await;
    live.prompt(&Prompt::from("x")).await.unwrap();
    assert_eq!(
        turn(&mut live).await,
        vec![
            SessionEvent::TurnStarted {},
            SessionEvent::TurnEnded(TurnEnd::Error {
                message: "busy".to_string()
            }),
        ]
    );
}

#[tokio::test]
async fn live_skips_unknown_notifications() {
    let fake = Fake::new();
    let mut lines = turn_begins("t1");
    lines.extend([
        note(
            "remoteControl/status/changed",
            json!({"status": "disabled"}),
        ),
        note(
            "mcpServer/startupStatus/updated",
            json!({"threadId": ID, "name": "codex_apps", "status": "ready"}),
        ),
        note(
            "turn/moderationMetadata",
            json!({"threadId": ID, "turnId": "t1"}),
        ),
        note("thread/settings/updated", json!({"threadId": ID})),
        note("foo/bar", json!({"threadId": ID})),
        note("foo/bar", json!({})),
        turn_ends("t1", "completed"),
    ]);
    let (mut live, _cli) = started(&fake, vec![on("turn/start", lines)]).await;
    live.prompt(&Prompt::from("x")).await.unwrap();
    assert_eq!(
        turn(&mut live).await,
        vec![
            SessionEvent::TurnStarted {},
            SessionEvent::TurnEnded(TurnEnd::Done)
        ]
    );
}

/// The `turn/start` lines the fake read, in order.
fn turn_starts(cli: &Path) -> Vec<Value> {
    sent(cli)
        .into_iter()
        .filter(|line| line["method"] == "turn/start")
        .map(|line| line["params"].clone())
        .collect()
}

/// A rule that runs each turn to its end at once.
fn quick_turns() -> Vec<(String, Vec<String>)> {
    let mut lines = turn_begins("t1");
    lines.push(turn_ends("t1", "completed"));
    vec![on("turn/start", lines)]
}

#[tokio::test]
async fn live_mode_rides_on_the_next_turn() {
    let fake = Fake::new();
    let (mut live, cli) = started(&fake, quick_turns()).await;
    let reply = live.set_mode("read-only").await.unwrap();
    assert_eq!(reply.await, Ok(Ok(())));
    assert_eq!(
        live.next_event().await,
        Some(SessionEvent::ModeChanged {
            mode: "read-only".to_string()
        })
    );
    live.prompt(&Prompt::from("one")).await.unwrap();
    turn(&mut live).await;
    live.prompt(&Prompt::from("two")).await.unwrap();
    turn(&mut live).await;

    let starts = turn_starts(&cli);
    assert_eq!(starts[0]["approvalPolicy"], "on-request");
    assert_eq!(
        starts[0]["sandboxPolicy"],
        json!({"type": "readOnly", "networkAccess": false})
    );
    assert!(starts[0].get("permissions").is_none());
    for key in [
        "approvalPolicy",
        "sandboxPolicy",
        "model",
        "effort",
        "permissions",
    ] {
        assert!(starts[1].get(key).is_none(), "{key}");
    }
}

#[tokio::test]
async fn live_mode_shapes() {
    let fake = Fake::new();
    let cli = fake.codex(quick_turns());
    let mut live = fake.start_with(None, Some(fake.agent_mcp())).await.unwrap();
    assert_eq!(live.next_event().await, Some(ready()));
    for mode in ["auto", "full-access"] {
        live.set_mode(mode).await.unwrap();
        live.prompt(&Prompt::from(mode)).await.unwrap();
        turn(&mut live).await;
    }

    let starts = turn_starts(&cli);
    assert_eq!(starts[0]["approvalPolicy"], "on-request");
    assert_eq!(
        starts[0]["sandboxPolicy"],
        json!({
            "type": "workspaceWrite",
            "writableRoots": [fake.drafts().to_string_lossy()],
            "networkAccess": false,
            "excludeTmpdirEnvVar": false,
            "excludeSlashTmp": false,
        })
    );
    assert_eq!(starts[1]["approvalPolicy"], "never");
    assert_eq!(
        starts[1]["sandboxPolicy"],
        json!({"type": "dangerFullAccess"})
    );
}

#[tokio::test]
async fn live_unknown_mode() {
    let fake = Fake::new();
    let (mut live, cli) = started(&fake, quick_turns()).await;
    assert_eq!(
        live.set_mode("bogus").await.err(),
        Some(DriverError::Rejected("unknown mode".to_string()))
    );
    live.prompt(&Prompt::from("x")).await.unwrap();
    assert_eq!(
        turn(&mut live).await,
        vec![
            SessionEvent::TurnStarted {},
            SessionEvent::TurnEnded(TurnEnd::Done)
        ]
    );
    let starts = turn_starts(&cli);
    for key in ["approvalPolicy", "sandboxPolicy", "model"] {
        assert!(starts[0].get(key).is_none(), "{key}");
    }
}

#[tokio::test]
async fn live_model_rides_on_the_next_turn() {
    let fake = Fake::new();
    let (mut live, cli) = started(&fake, quick_turns()).await;
    let reply = live.set_model("gpt-5.6-luna").await.unwrap();
    assert_eq!(reply.await, Ok(Ok(())));
    assert_eq!(
        live.next_event().await,
        Some(SessionEvent::ModelChanged {
            model: "gpt-5.6-luna".to_string()
        })
    );
    live.prompt(&Prompt::from("x")).await.unwrap();
    turn(&mut live).await;
    assert_eq!(turn_starts(&cli)[0]["model"], "gpt-5.6-luna");
}

/// `model/list` with the models `sol` (the one of the start, `gpt-5.6-sol`), `mini` and `plain`,
/// each with its efforts and default; written by hand after `model_list.json`.
fn effort_models() -> (String, Vec<String>) {
    let model = |id: &str, efforts: &[&str], default: &str| {
        let efforts: Vec<Value> = efforts
            .iter()
            .map(|effort| json!({"reasoningEffort": effort, "description": ""}))
            .collect();
        json!({"id": id, "displayName": id, "hidden": false,
               "supportedReasoningEfforts": efforts, "defaultReasoningEffort": default})
    };
    let models = [
        model("gpt-5.6-sol", &["low", "medium", "xhigh"], "low"),
        model("mini", &["low", "high"], "high"),
        model("wide", &["low", "medium", "high", "xhigh"], "medium"),
        model("plain", &[], "medium"),
    ];
    on(
        "model/list",
        vec![reply(&json!({"data": models, "nextCursor": null}))],
    )
}

/// The efforts of the model in `model_list.json`.
const LUNA: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
const SOL: [&str; 3] = ["low", "medium", "xhigh"];
const MINI: [&str; 2] = ["low", "high"];
const WIDE: [&str; 4] = ["low", "medium", "high", "xhigh"];

fn effort_changed(ids: &[&str], effort: Option<&str>) -> SessionEvent {
    SessionEvent::EffortChanged {
        efforts: ids.iter().map(|id| Choice::effort(id)).collect(),
        effort: effort.map(str::to_string),
    }
}

fn model_changed(model: &str) -> SessionEvent {
    SessionEvent::ModelChanged {
        model: model.to_string(),
    }
}

/// A conversation on [`effort_models`] answering by `rules`, past its `Ready`: `medium` is in use.
async fn started_with_efforts(
    fake: &Fake,
    mut rules: Vec<(String, Vec<String>)>,
) -> (Box<dyn LiveSession>, PathBuf) {
    rules.push(effort_models());
    let cli = fake.codex(rules);
    let mut live = fake.start(None).await.unwrap();
    match live.next_event().await {
        Some(SessionEvent::Ready {
            efforts, effort, ..
        }) => assert_eq!(
            SessionEvent::EffortChanged { efforts, effort },
            effort_changed(&SOL, Some("medium"))
        ),
        other => panic!("{other:?}"),
    }
    (live, cli)
}

async fn next_events(live: &mut Box<dyn LiveSession>, n: usize) -> Vec<SessionEvent> {
    let mut events = Vec::new();
    for _ in 0..n {
        events.push(live.next_event().await.unwrap());
    }
    events
}

#[tokio::test]
async fn live_resume_tells_the_effort() {
    let fake = Fake::new();
    fake.codex(vec![effort_models()]);
    let mut live = fake.start(Some(ID)).await.unwrap();
    assert!(matches!(
        live.next_event().await,
        Some(SessionEvent::History { .. })
    ));
    assert!(matches!(
        live.next_event().await,
        Some(SessionEvent::Ready { efforts, effort, .. })
            if efforts.len() == SOL.len() && effort.as_deref() == Some("medium")
    ));
}

/// The rule answering `method` (`fixture`) with no effort: the user's config has none.
fn unset_effort(fake: &Fake, method: &str, fixture: &str) -> (String, Vec<String>) {
    let mut result = fake.json(fixture);
    result["reasoningEffort"] = Value::Null;
    on(method, vec![reply(&result)])
}

/// A new conversation on [`effort_models`] whose effort is not set, past its `Ready`: `low`, the
/// default of its model, is in use.
async fn started_unset(
    fake: &Fake,
    mut rules: Vec<(String, Vec<String>)>,
) -> (Box<dyn LiveSession>, PathBuf) {
    rules.push(unset_effort(fake, "thread/start", "thread_start.json"));
    rules.push(effort_models());
    let cli = fake.codex(rules);
    let mut live = fake.start(None).await.unwrap();
    assert_eq!(
        ready_effort(&mut live).await,
        effort_changed(&SOL, Some("low"))
    );
    (live, cli)
}

/// The efforts of the `Ready`, which comes next or after the history.
async fn ready_effort(live: &mut Box<dyn LiveSession>) -> SessionEvent {
    loop {
        match live.next_event().await {
            Some(SessionEvent::History { .. }) => {}
            Some(SessionEvent::Ready {
                efforts, effort, ..
            }) => return SessionEvent::EffortChanged { efforts, effort },
            other => panic!("{other:?}"),
        }
    }
}

#[tokio::test]
async fn live_an_effort_not_set_is_the_models_default() {
    let fake = Fake::new();
    let (mut live, cli) = started_unset(&fake, quick_turns()).await;
    live.prompt(&Prompt::from("x")).await.unwrap();
    turn(&mut live).await;
    // Only shown: the user picked none.
    assert!(turn_starts(&cli)[0].get("effort").is_none());

    let fake = Fake::new();
    fake.codex(vec![
        unset_effort(&fake, "thread/resume", "thread_resume.json"),
        effort_models(),
    ]);
    let mut live = fake.start(Some(ID)).await.unwrap();
    assert_eq!(
        ready_effort(&mut live).await,
        effort_changed(&SOL, Some("low"))
    );

    // A default the model does not list, as Codex gives one without any.
    let fake = Fake::new();
    let (on_list, lines) = effort_models();
    let default = "\"defaultReasoningEffort\":\"low\"";
    assert!(lines[0].contains(default));
    let lines = vec![lines[0].replace(default, "\"defaultReasoningEffort\":\"none\"")];
    fake.codex(vec![
        unset_effort(&fake, "thread/start", "thread_start.json"),
        (on_list, lines),
    ]);
    let mut live = fake.start(None).await.unwrap();
    assert_eq!(ready_effort(&mut live).await, effort_changed(&SOL, None));
}

#[tokio::test]
async fn live_a_refused_switch_goes_back_to_the_default() {
    for model in [None, Some("mini")] {
        let fake = Fake::new();
        let (mut live, cli) = started_unset(&fake, refusing()).await;
        let mut expected = vec![];
        if let Some(model) = model {
            live.set_model(model).await.unwrap();
            live.set_effort("low").await.unwrap();
            expected.extend([
                model_changed(model),
                effort_changed(&MINI, Some("high")),
                effort_changed(&MINI, Some("low")),
                model_changed("gpt-5.6-sol"),
            ]);
        } else {
            live.set_effort("xhigh").await.unwrap();
            expected.push(effort_changed(&SOL, Some("xhigh")));
        }
        expected.push(effort_changed(&SOL, Some("low")));
        live.prompt(&Prompt::from("refused")).await.unwrap();
        let events = turn(&mut live).await;
        assert_eq!(events[..expected.len()], expected);
        live.prompt(&Prompt::from("x")).await.unwrap();
        turn(&mut live).await;
        assert!(turn_starts(&cli)[1].get("effort").is_none());
    }
}

#[tokio::test]
async fn live_an_effort_not_set_is_never_sent() {
    // The model in use is not in `model/list`, as one of the user's own provider.
    let fake = Fake::new();
    let mut own = fake.json("thread_start.json");
    own["reasoningEffort"] = Value::Null;
    own["model"] = json!("own");
    let mut rules = quick_turns();
    rules.extend([on("thread/start", vec![reply(&own)]), effort_models()]);
    let cli = fake.codex(rules);
    let mut live = fake.start(None).await.unwrap();
    assert_eq!(ready_effort(&mut live).await, effort_changed(&[], None));

    // `mini` has the default of `gpt-5.6-sol` too, but Codex works with its own.
    let models = [
        ("gpt-5.6-sol", effort_changed(&SOL, Some("low"))),
        ("mini", effort_changed(&MINI, Some("high"))),
        ("own", effort_changed(&[], None)),
    ];
    for (model, changed) in models {
        live.set_model(model).await.unwrap();
        live.prompt(&Prompt::from("x")).await.unwrap();
        assert_eq!(
            turn(&mut live).await[..2],
            [model_changed(model), changed],
            "{model}"
        );
    }
    let starts = turn_starts(&cli);
    assert_eq!(starts.len(), 3);
    for start in &starts {
        assert!(start.get("effort").is_none(), "{start}");
    }

    // Once picked, it is set.
    live.set_model("wide").await.unwrap();
    live.set_effort("xhigh").await.unwrap();
    live.prompt(&Prompt::from("x")).await.unwrap();
    turn(&mut live).await;
    live.set_model("mini").await.unwrap();
    live.prompt(&Prompt::from("x")).await.unwrap();
    turn(&mut live).await;
    let starts = turn_starts(&cli);
    assert_eq!(starts[3]["effort"], "xhigh");
    assert_eq!(starts[4]["effort"], "high");
}

#[tokio::test]
async fn live_a_refused_pick_is_not_set_for_a_newer_model() {
    // The model picked meanwhile has the refused effort, or not and its default took its place.
    for (model, changed) in [
        ("wide", effort_changed(&WIDE, Some("medium"))),
        ("mini", effort_changed(&MINI, Some("high"))),
    ] {
        let fake = Fake::new();
        let (mut live, cli) = started_unset(&fake, refusing()).await;
        live.set_effort("xhigh").await.unwrap();
        live.prompt(&Prompt::from("refused")).await.unwrap();
        live.set_model(model).await.unwrap();
        let events = turn(&mut live).await;
        let shown = events
            .iter()
            .rfind(|e| matches!(e, SessionEvent::EffortChanged { .. }));
        assert_eq!(shown, Some(&changed));
        live.prompt(&Prompt::from("x")).await.unwrap();
        turn(&mut live).await;
        let start = &turn_starts(&cli)[1];
        assert_eq!(start["model"], model);
        assert!(start.get("effort").is_none(), "{start}");
    }
}

#[tokio::test]
async fn live_effort_rides_on_the_next_turn() {
    let fake = Fake::new();
    let (mut live, cli) = started_with_efforts(&fake, quick_turns()).await;
    assert_eq!(
        live.set_effort("high").await.err(),
        Some(DriverError::Rejected("unknown effort".to_string()))
    );
    let reply = live.set_effort("xhigh").await.unwrap();
    assert_eq!(reply.await, Ok(Ok(())));
    assert_eq!(
        live.next_event().await,
        Some(effort_changed(&SOL, Some("xhigh")))
    );
    for _ in 0..2 {
        live.prompt(&Prompt::from("x")).await.unwrap();
        turn(&mut live).await;
    }
    let starts = turn_starts(&cli);
    assert_eq!(starts[0]["effort"], "xhigh");
    assert!(starts[0].get("model").is_none());
    // Sent once: Codex keeps it.
    assert!(starts[1].get("effort").is_none());
}

#[tokio::test]
async fn live_another_model_has_its_own_efforts() {
    // The model picked, the events, and what the next `turn/start` carries as its effort.
    let cases = [
        (
            "mini",
            Some(effort_changed(&MINI, Some("high"))),
            json!("high"),
        ),
        // It has the one in use, which Codex keeps.
        (
            "wide",
            Some(effort_changed(&WIDE, Some("medium"))),
            Value::Null,
        ),
        ("plain", Some(effort_changed(&[], None)), Value::Null),
        // Not in `model/list`.
        ("own", Some(effort_changed(&[], None)), Value::Null),
    ];
    for (model, changed, carried) in cases {
        let fake = Fake::new();
        let (mut live, cli) = started_with_efforts(&fake, quick_turns()).await;
        live.set_model(model).await.unwrap();
        live.prompt(&Prompt::from("x")).await.unwrap();
        let mut expected = vec![model_changed(model)];
        expected.extend(changed);
        expected.push(SessionEvent::TurnStarted {});
        expected.push(SessionEvent::TurnEnded(TurnEnd::Done));
        assert_eq!(turn(&mut live).await, expected, "{model}");
        let start = &turn_starts(&cli)[0];
        assert_eq!(start["model"], model);
        assert_eq!(start["effort"], carried, "{model}");
    }
}

#[tokio::test]
async fn live_an_effort_picked_before_the_model_is_not_sent_without_it() {
    let fake = Fake::new();
    let (mut live, cli) = started_with_efforts(&fake, quick_turns()).await;
    live.set_effort("xhigh").await.unwrap();
    live.set_model("plain").await.unwrap();
    // Back at a model with efforts: which one Codex would use is not known, so the default.
    live.prompt(&Prompt::from("x")).await.unwrap();
    turn(&mut live).await;
    live.set_model("gpt-5.6-sol").await.unwrap();
    live.prompt(&Prompt::from("x")).await.unwrap();
    assert_eq!(
        turn(&mut live).await[..2],
        [
            model_changed("gpt-5.6-sol"),
            effort_changed(&SOL, Some("low"))
        ]
    );
    let starts = turn_starts(&cli);
    assert!(starts[0].get("effort").is_none());
    assert_eq!(starts[1]["effort"], "low");
}

/// Refuses the `turn/start` that says `refused`; the others run.
fn refusing() -> Vec<(String, Vec<String>)> {
    let mut rules = vec![(
        "\"refused\"".to_string(),
        vec![error_reply(-32600, "not allowed")],
    )];
    rules.extend(quick_turns());
    rules
}

#[tokio::test]
async fn live_refused_effort_goes_back() {
    let fake = Fake::new();
    let (mut live, cli) = started_with_efforts(&fake, refusing()).await;
    let refused = [
        SessionEvent::TurnStarted {},
        SessionEvent::TurnEnded(TurnEnd::Error {
            message: "not allowed".to_string(),
        }),
    ];
    // Alone.
    live.set_effort("xhigh").await.unwrap();
    live.prompt(&Prompt::from("refused")).await.unwrap();
    let mut expected = vec![
        effort_changed(&SOL, Some("xhigh")),
        effort_changed(&SOL, Some("medium")),
    ];
    expected.extend(refused.clone());
    assert_eq!(turn(&mut live).await, expected);

    // With the model it came with.
    live.set_model("mini").await.unwrap();
    live.prompt(&Prompt::from("refused")).await.unwrap();
    let mut expected = vec![
        model_changed("mini"),
        effort_changed(&MINI, Some("high")),
        model_changed("gpt-5.6-sol"),
        effort_changed(&SOL, Some("medium")),
    ];
    expected.extend(refused);
    assert_eq!(turn(&mut live).await, expected);

    live.prompt(&Prompt::from("x")).await.unwrap();
    turn(&mut live).await;
    let start = &turn_starts(&cli)[2];
    for key in ["model", "effort"] {
        assert!(start.get(key).is_none(), "{key}");
    }
}

#[tokio::test]
async fn live_refused_effort_keeps_a_newer_pick() {
    // A newer effort of the model that is refused: not one of the model gone back to.
    let fake = Fake::new();
    let (mut live, cli) = started_with_efforts(&fake, refusing()).await;
    live.set_model("wide").await.unwrap();
    live.prompt(&Prompt::from("refused")).await.unwrap();
    live.set_effort("high").await.unwrap();
    turn(&mut live).await;
    live.prompt(&Prompt::from("x")).await.unwrap();
    turn(&mut live).await;
    let start = &turn_starts(&cli)[1];
    assert!(start.get("model").is_none());
    assert_eq!(start["effort"], "low");

    // A newer model, which has the effort that is still in use.
    let fake = Fake::new();
    let (mut live, cli) = started_with_efforts(&fake, refusing()).await;
    live.set_effort("xhigh").await.unwrap();
    live.prompt(&Prompt::from("refused")).await.unwrap();
    live.set_model("wide").await.unwrap();
    assert_eq!(
        next_events(&mut live, 4).await,
        [
            effort_changed(&SOL, Some("xhigh")),
            model_changed("wide"),
            effort_changed(&WIDE, Some("xhigh")),
            effort_changed(&WIDE, Some("medium")),
        ]
    );
    turn(&mut live).await;
    live.prompt(&Prompt::from("x")).await.unwrap();
    turn(&mut live).await;
    let start = &turn_starts(&cli)[1];
    assert_eq!(start["model"], "wide");
    assert!(start.get("effort").is_none());
}

/// The events up to and with the next `Request`, and that request.
async fn until_request(live: &mut Box<dyn LiveSession>) -> (Vec<SessionEvent>, Request) {
    let mut events = Vec::new();
    loop {
        let event = live.next_event().await.unwrap();
        if let SessionEvent::Request(request) = &event {
            let request = request.clone();
            events.push(event);
            return (events, request);
        }
        events.push(event);
    }
}

fn option(id: &str) -> Answer {
    Answer::Option {
        option_id: id.to_string(),
    }
}

fn closed(request_id: &str, outcome: RequestOutcome, label: Option<&str>) -> SessionEvent {
    SessionEvent::RequestClosed {
        request_id: request_id.to_string(),
        outcome,
        label: label.map(str::to_string),
        by: None,
    }
}

/// The line the fake read that answers Codex's request `id`, once it has.
async fn answer_to(cli: &Path, id: i64) -> Value {
    wait_sent(cli, |line| line["id"] == id && line.get("method").is_none()).await
}

/// The `result` of the `out` line of a recorded sample that answered a request: the same as
/// what the Hub must send.
fn recorded_answer(result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": 0, "result": result})
}

#[tokio::test]
async fn live_permission_requests() {
    let fake = Fake::new();
    let rules = vec![
        on("turn/start", fake.jsonl("requests_approval_turn.jsonl")),
        (
            r#""decision":"accept""#.to_string(),
            fake.jsonl("requests_approval_accepted.jsonl"),
        ),
        (
            r#""decision":"decline""#.to_string(),
            fake.jsonl("requests_approval_declined.jsonl"),
        ),
    ];
    let (mut live, cli) = started(&fake, rules).await;
    live.prompt(&Prompt::from("x")).await.unwrap();

    let (_, request) = until_request(&mut live).await;
    assert_eq!(request.request_id, "c0");
    assert_eq!(request.title, "Run mkdir newdir");
    live.answer("c0", option("accept")).await.unwrap();
    assert_eq!(
        answer_to(&cli, 0).await,
        recorded_answer(json!({"decision": "accept"}))
    );

    let (events, request) = until_request(&mut live).await;
    assert_eq!(
        events[0],
        closed("c0", RequestOutcome::Answered, Some("Allow once"))
    );
    // Codex confirms the answered request: nothing more is closed.
    assert!(
        !events[1..]
            .iter()
            .any(|e| matches!(e, SessionEvent::RequestClosed { .. })),
        "{events:?}"
    );
    assert_eq!(request.request_id, "c1");
    // Outside the working folder: the path as Codex gave it.
    assert_eq!(
        request.title,
        format!("Edit {}", fake.outside_file().to_string_lossy())
    );
    live.answer("c1", option("decline")).await.unwrap();
    let answer = answer_to(&cli, 1).await;
    assert_eq!(answer["result"], json!({"decision": "decline"}));

    let events = turn(&mut live).await;
    assert_eq!(
        events[0],
        closed("c1", RequestOutcome::Answered, Some("Deny"))
    );
    assert_eq!(events.last(), Some(&SessionEvent::TurnEnded(TurnEnd::Done)));
}

#[tokio::test]
async fn live_elicitation_and_question() {
    let fake = Fake::new();
    let rules = vec![
        on("turn/start", fake.jsonl("requests_mcp_turn.jsonl")),
        (
            r#""action":"accept""#.to_string(),
            fake.jsonl("requests_mcp_accepted.jsonl"),
        ),
    ];
    let (mut live, cli) = started(&fake, rules).await;
    live.prompt(&Prompt::from("x")).await.unwrap();
    let (_, request) = until_request(&mut live).await;
    assert_eq!(request.request_id, "c0");
    assert_eq!(
        request.title,
        "Allow the hub MCP server to run tool \"hub_echo\"?"
    );
    live.answer("c0", option("accept")).await.unwrap();
    // mcp_inject.jsonl:46.
    assert_eq!(
        answer_to(&cli, 0).await,
        recorded_answer(json!({"action": "accept", "content": null, "_meta": null}))
    );
    let events = turn(&mut live).await;
    assert_eq!(
        events[0],
        closed("c0", RequestOutcome::Answered, Some("Allow"))
    );
    assert_eq!(events.last(), Some(&SessionEvent::TurnEnded(TurnEnd::Done)));

    let fake = Fake::new();
    let rules = vec![
        on("turn/start", fake.jsonl("requests_question_turn.jsonl")),
        (
            r#""answers""#.to_string(),
            fake.jsonl("requests_question_answered.jsonl"),
        ),
    ];
    let (mut live, cli) = started(&fake, rules).await;
    live.prompt(&Prompt::from("x")).await.unwrap();
    let (_, request) = until_request(&mut live).await;
    assert_eq!(request.title, "Language");
    let answers = [(
        "language".to_string(),
        vec!["Python (Recommended)".to_string()],
    )];
    live.answer(
        "c0",
        Answer::Answers {
            answers: answers.into_iter().collect(),
            own: Default::default(),
        },
    )
    .await
    .unwrap();
    // user_input.jsonl:41.
    assert_eq!(
        answer_to(&cli, 0).await,
        recorded_answer(json!({"answers": {"language": {"answers": ["Python (Recommended)"]}}}))
    );
    let events = turn(&mut live).await;
    assert_eq!(
        events[0],
        closed("c0", RequestOutcome::Answered, Some("Python (Recommended)"))
    );
    assert_eq!(events.last(), Some(&SessionEvent::TurnEnded(TurnEnd::Done)));
}

/// A request of `method` with Codex's JSON-RPC id `id` and `params`, of this thread.
fn asks(id: i64, method: &str, mut params: Value) -> String {
    params["threadId"] = json!(ID);
    params["turnId"] = json!("t1");
    params["itemId"] = json!(format!("item-{id}"));
    json!({"method": method, "id": id, "params": params}).to_string()
}

#[tokio::test]
async fn live_own_words_answer_a_question() {
    let fake = Fake::new();
    let rules = vec![
        on("turn/start", fake.jsonl("requests_question_turn.jsonl")),
        (
            r#""answers""#.to_string(),
            fake.jsonl("requests_question_answered.jsonl"),
        ),
    ];
    let (mut live, cli) = started(&fake, rules).await;
    live.prompt(&Prompt::from("x")).await.unwrap();
    let (_, request) = until_request(&mut live).await;
    assert!(request.questions[0].own);
    let typed = Answer::Answers {
        answers: [("language".to_string(), Vec::new())].into(),
        own: [("language".to_string(), "Rust, please".to_string())].into(),
    };
    live.answer("c0", typed).await.unwrap();
    assert_eq!(
        answer_to(&cli, 0).await,
        recorded_answer(json!({"answers": {"language": {"answers": ["Rust, please"]}}}))
    );
    assert_eq!(
        turn(&mut live).await[0],
        closed("c0", RequestOutcome::Answered, Some("Rust, please"))
    );
}

#[tokio::test]
async fn live_refuses_requests() {
    let fake = Fake::new();
    let question = |id: &str| json!({"id": id, "question": "Which?", "options": [{"label": "A"}]});
    let kinds = [
        (
            "item/commandExecution/requestApproval",
            // `decline` is not in the list, and Codex takes it all the same.
            json!({"command": "ls", "availableDecisions": ["accept", "cancel"]}),
            json!({"decision": "decline"}),
        ),
        (
            "item/fileChange/requestApproval",
            json!({}),
            json!({"decision": "decline"}),
        ),
        (
            "execCommandApproval",
            json!({"command": ["ls"]}),
            json!({"decision": "denied"}),
        ),
        (
            "applyPatchApproval",
            json!({"fileChanges": {"a.rs": {}}}),
            json!({"decision": "denied"}),
        ),
        (
            "item/permissions/requestApproval",
            json!({"permissions": {"network": {"enabled": true}}}),
            json!({"permissions": {}, "scope": "turn"}),
        ),
        (
            "mcpServer/elicitation/request",
            json!({"mode": "form", "message": "Go on?", "requestedSchema": {"properties": {}}}),
            json!({"action": "decline", "content": null, "_meta": null}),
        ),
        (
            "item/tool/requestUserInput",
            json!({"questions": [question("a"), question("b")]}),
            json!({"answers": {"a": {"answers": []}, "b": {"answers": []}}}),
        ),
    ];
    let mut lines = turn_begins("t1");
    for (id, (method, params, _)) in (0i64..).zip(&kinds) {
        lines.push(asks(id, method, params.clone()));
    }
    let (mut live, cli) = started(&fake, vec![on("turn/start", lines)]).await;
    live.prompt(&Prompt::from("x")).await.unwrap();
    for _ in &kinds {
        until_request(&mut live).await;
    }
    for (id, (method, _, result)) in (0i64..).zip(&kinds) {
        let request_id = format!("c{id}");
        live.refuse(&request_id, "Why?").await.unwrap();
        assert_eq!(answer_to(&cli, id).await["result"], *result, "{method}");
        assert_eq!(
            live.next_event().await,
            Some(closed(
                &request_id,
                RequestOutcome::Answered,
                Some("Replied")
            )),
            "{method}"
        );
        assert!(matches!(
            live.refuse(&request_id, "Why?").await,
            Err(DriverError::Protocol(_))
        ));
    }
}

#[tokio::test]
async fn live_child_requests_are_shown() {
    let fake = Fake::new();
    let rules = vec![
        on("turn/start", fake.jsonl("requests_child_turn.jsonl")),
        (
            r#""decision":"accept""#.to_string(),
            fake.jsonl("requests_child_accepted.jsonl"),
        ),
    ];
    let (mut live, cli) = started(&fake, rules).await;
    live.prompt(&Prompt::from("x")).await.unwrap();
    let (_, request) = until_request(&mut live).await;
    assert_eq!(request.request_id, "c0");
    assert_eq!(request.title, "/root/make_sub1: Run mkdir sub1");
    live.answer("c0", option("accept")).await.unwrap();
    assert_eq!(
        answer_to(&cli, 0).await,
        recorded_answer(json!({"decision": "accept"}))
    );
    let events = turn(&mut live).await;
    assert_eq!(
        events[0],
        closed("c0", RequestOutcome::Answered, Some("Allow once"))
    );
    assert_eq!(events.last(), Some(&SessionEvent::TurnEnded(TurnEnd::Done)));
}

/// A command approval of this thread with Codex's JSON-RPC id `id`.
fn command_approval(id: i64, turn: &str) -> String {
    json!({
        "method": "item/commandExecution/requestApproval",
        "id": id,
        "params": {
            "threadId": ID,
            "turnId": turn,
            "itemId": format!("exec-{id}"),
            "command": "ls",
            "commandActions": [{"type": "unknown", "command": "ls"}],
        },
    })
    .to_string()
}

fn resolved(id: i64) -> String {
    note(
        "serverRequest/resolved",
        json!({"threadId": ID, "requestId": id}),
    )
}

#[tokio::test]
async fn live_resolved_requests_close() {
    let fake = Fake::new();
    // Codex takes back a request not answered yet.
    let mut first = turn_begins("t1");
    first.extend([
        command_approval(0, "t1"),
        resolved(0),
        turn_ends("t1", "completed"),
    ]);
    // Codex confirms a request answered.
    let mut second = turn_begins("t2");
    second.push(command_approval(1, "t2"));
    let rules = vec![
        (r#""text":"second""#.to_string(), second),
        on("turn/start", first),
        (
            r#""decision":"accept""#.to_string(),
            vec![resolved(1), turn_ends("t2", "completed")],
        ),
    ];
    let (mut live, _cli) = started(&fake, rules).await;

    live.prompt(&Prompt::from("first")).await.unwrap();
    let events = turn(&mut live).await;
    assert_eq!(
        events[2..],
        [
            closed("c0", RequestOutcome::Cancelled, None),
            SessionEvent::TurnEnded(TurnEnd::Done),
        ]
    );

    live.prompt(&Prompt::from("second")).await.unwrap();
    until_request(&mut live).await;
    live.answer("c1", option("accept")).await.unwrap();
    assert_eq!(
        turn(&mut live).await,
        vec![
            closed("c1", RequestOutcome::Answered, Some("Allow once")),
            SessionEvent::TurnEnded(TurnEnd::Done),
        ]
    );
}

#[tokio::test]
async fn live_unknown_requests_get_method_not_found() {
    let fake = Fake::new();
    let mut lines = turn_begins("t1");
    lines.extend([
        r#"{"method":"item/tool/call","id":7,"params":{}}"#.to_string(),
        turn_ends("t1", "completed"),
    ]);
    let (mut live, cli) = started(&fake, vec![on("turn/start", lines)]).await;
    live.prompt(&Prompt::from("x")).await.unwrap();
    assert_eq!(
        turn(&mut live).await,
        vec![
            SessionEvent::TurnStarted {},
            SessionEvent::TurnEnded(TurnEnd::Done)
        ]
    );
    assert_eq!(
        answer_to(&cli, 7).await,
        json!({"jsonrpc": "2.0", "id": 7, "error": {"code": -32601, "message": "Method not found"}})
    );
    assert_eq!(
        live.answer("c9", option("accept")).await,
        Err(DriverError::Protocol("no pending request c9".to_string()))
    );
}

fn compact() -> HubCommand {
    HubCommand::Compact {
        instruction: Some("keep it".to_string()),
    }
}

fn compact_events(manual: bool, ok: bool) -> [String; 2] {
    let trigger = if manual { "Manual" } else { "Auto" };
    [
        format!("CompactStarted {{ trigger: {trigger} }}"),
        format!("CompactEnded {{ ok: {ok} }}"),
    ]
}

#[tokio::test]
async fn live_compact_runs_codex_compaction() {
    let fake = Fake::new();
    let rules = vec![on("thread/compact/start", fake.jsonl("compact.jsonl"))];
    let (mut live, cli) = started(&fake, rules).await;
    live.run_command(&compact()).await.unwrap();
    let events = turn(&mut live).await;

    // The instruction is not sent: Codex's compaction takes none.
    assert_eq!(
        request(&sent(&cli), "thread/compact/start")["params"],
        json!({"threadId": ID})
    );
    let [started, ended] = compact_events(true, true);
    let briefs = briefs(&events);
    assert_eq!(briefs[0], "turn_started");
    assert_eq!(briefs[1], started);
    assert!(briefs[2].starts_with("usage"));
    assert_eq!(briefs[3], "quota 5h,7d");
    assert_eq!(briefs[4], ended);
    assert_eq!(briefs[5], "turn_ended Done");
    assert_eq!(briefs.len(), 6);
}

#[tokio::test]
async fn live_auto_compaction() {
    let fake = Fake::new();
    // compact_auto.jsonl:3049-3052 inside the turn they belong to (its response, its
    // `turn/started` and its `turn/completed`, lines 26, 28 and 3067).
    let rules = vec![on("turn/start", fake.jsonl("compact_auto_mid_turn.jsonl"))];
    let (mut live, _cli) = started(&fake, rules).await;
    live.prompt(&Prompt::from("x")).await.unwrap();
    let briefs = briefs(&turn(&mut live).await);
    let [started, ended] = compact_events(false, true);
    assert_eq!(briefs[0], "turn_started");
    assert_eq!(briefs[1], started);
    assert!(briefs[2].starts_with("usage"));
    assert_eq!(briefs[3], "quota 5h,7d");
    assert_eq!(briefs[4], ended);
    assert_eq!(briefs[5], "turn_ended Done");
    assert_eq!(briefs.len(), 6);
}

#[tokio::test]
async fn live_compact_failures() {
    let refused = vec![error_reply(-32600, "no")];
    let ending = |status: &str, error: Value| {
        let mut lines = vec![
            reply(&json!({})),
            note(
                "turn/started",
                json!({"threadId": ID, "turn": {"id": "c1", "status": "inProgress"}}),
            ),
            note(
                "item/started",
                json!({"threadId": ID, "turnId": "c1", "item": {"type": "contextCompaction", "id": "k1"}}),
            ),
        ];
        lines.push(note(
            "turn/completed",
            json!({"threadId": ID, "turn": {"id": "c1", "status": status, "error": error}}),
        ));
        lines
    };
    let cases = [
        (refused, "Error { message: \"no\" }"),
        (
            ending("failed", json!({"message": "x"})),
            "Error { message: \"x\" }",
        ),
        (ending("interrupted", Value::Null), "Interrupted"),
    ];
    for (lines, end) in cases {
        let fake = Fake::new();
        let (mut live, _cli) = started(&fake, vec![on("thread/compact/start", lines)]).await;
        live.run_command(&compact()).await.unwrap();
        let [started, ended] = compact_events(true, false);
        assert_eq!(
            briefs(&turn(&mut live).await),
            vec![
                "turn_started".to_string(),
                started,
                ended,
                format!("turn_ended {end}")
            ]
        );
    }
}

const PING: &str = "exec-0cee1e35-f5f1-4c60-a52d-bd18b939a943";
const CHILD: &str = "01a272c6-47c0-74c0-9ac3-5b3d4990e26f";

/// Reads events until `reply` is answered; returns the answer and the events read meanwhile.
async fn reply_of(
    live: &mut Box<dyn LiveSession>,
    mut reply: Reply,
) -> (Result<(), DriverError>, Vec<SessionEvent>) {
    let mut events = Vec::new();
    loop {
        tokio::select! {
            answer = &mut reply => return (answer.expect("the reply was dropped"), events),
            event = live.next_event() => events.push(event.expect("ended")),
        }
    }
}

/// Reads events until one `matches` accepts; returns them all.
async fn until(
    live: &mut Box<dyn LiveSession>,
    matches: impl Fn(&SessionEvent) -> bool,
) -> Vec<SessionEvent> {
    let mut events = Vec::new();
    loop {
        let event = live.next_event().await.expect("ended");
        let found = matches(&event);
        events.push(event);
        if found {
            return events;
        }
    }
}

/// The one `Background` among `events` read so far, or read next.
async fn background_settled(
    live: &mut Box<dyn LiveSession>,
    mut events: Vec<SessionEvent>,
) -> Vec<BackgroundItem> {
    if background_of(&events).is_empty() {
        events.extend(until(live, |e| matches!(e, SessionEvent::Background { .. })).await);
    }
    let lists = background_of(&events);
    assert_eq!(lists.len(), 1, "{events:?}");
    lists[0].clone()
}

fn background_of(events: &[SessionEvent]) -> Vec<&Vec<BackgroundItem>> {
    events
        .iter()
        .filter_map(|event| match event {
            SessionEvent::Background { items } => Some(items),
            _ => None,
        })
        .collect()
}

/// The params of each request `method` the fake read, in order.
fn requests_of(cli: &Path, method: &str) -> Vec<Value> {
    sent(cli)
        .into_iter()
        .filter(|line| line["method"] == method)
        .map(|line| line["params"].clone())
        .collect()
}

/// A line that makes an event of its own, after lines that make none: once it is read, so
/// are they. Hand-written.
fn marker() -> String {
    note(
        "account/rateLimits/updated",
        json!({"rateLimits": {"primary": {"usedPercent": 1, "windowDurationMins": 300}}}),
    )
}

/// Runs the first turn of `background.jsonl` (`ping -t` left running) and checks the
/// background it ends with.
async fn ping_left_running(live: &mut Box<dyn LiveSession>) {
    live.prompt(&Prompt::from("x")).await.unwrap();
    let events = turn(live).await;
    let at = events.len() - 2;
    let SessionEvent::Background { items } = &events[at] else {
        panic!("no background before the end: {events:?}");
    };
    assert_eq!(items.len(), 1);
    let item = &items[0];
    assert_eq!(item.id, PING);
    assert_eq!(item.kind, BackgroundKind::Shell);
    assert_eq!(item.description, "ping -t 127.0.0.1");
    assert!(item.stoppable);
    assert!(item.started_at.is_some());
    assert_eq!(background_of(&events).len(), 1);
}

#[tokio::test]
async fn live_background_commands() {
    let fake = Fake::new();
    let rules = vec![on("turn/start", fake.jsonl("background.jsonl"))];
    let (mut live, _cli) = started(&fake, rules).await;
    ping_left_running(&mut live).await;
}

#[tokio::test]
async fn live_stop_a_background_command() {
    let fake = Fake::new();
    let rules = vec![
        on("turn/start", fake.jsonl("background.jsonl")),
        on(
            "thread/backgroundTerminals/terminate",
            fake.jsonl("background_terminated.jsonl"),
        ),
    ];
    let (mut live, cli) = started(&fake, rules).await;
    ping_left_running(&mut live).await;
    let stopping = live.stop_task(PING).await.unwrap();
    let (answer, events) = reply_of(&mut live, stopping).await;
    assert_eq!(answer, Ok(()));
    assert_eq!(background_settled(&mut live, events).await, Vec::new());
    assert_eq!(
        requests_of(&cli, "thread/backgroundTerminals/terminate"),
        vec![json!({"threadId": ID, "processId": "6824"})]
    );
    assert!(requests_of(&cli, "thread/backgroundTerminals/list").is_empty());

    let fake = Fake::new();
    let rules = vec![
        on("turn/start", fake.jsonl("background.jsonl")),
        on(
            "thread/backgroundTerminals/terminate",
            vec![reply(&json!({"terminated": false}))],
        ),
    ];
    let (mut live, _cli) = started(&fake, rules).await;
    ping_left_running(&mut live).await;
    let answer = live.stop_task(PING).await.unwrap();
    let (answer, events) = reply_of(&mut live, answer).await;
    assert_eq!(
        answer,
        Err(DriverError::Rejected(
            "Codex didn't stop the command".to_string()
        ))
    );
    assert!(events.is_empty(), "{events:?}");
}

#[tokio::test]
async fn live_stop_finds_the_process_id() {
    let fake = Fake::new();
    // Hand-changed: the command's start without its process id.
    let lines: Vec<String> = fake
        .jsonl("background.jsonl")
        .into_iter()
        .map(|line| {
            if line.contains(r#""method":"item/started""#) && line.contains(PING) {
                line.replace(r#""processId":"6824""#, r#""processId":null"#)
            } else {
                line
            }
        })
        .collect();
    assert!(
        lines
            .iter()
            .any(|line| line.contains(r#""processId":null"#))
    );
    let rules = vec![
        on("turn/start", lines),
        on(
            "thread/backgroundTerminals/list",
            vec![fake.fixture("background_list.json").trim().to_string()],
        ),
        on(
            "thread/backgroundTerminals/terminate",
            fake.jsonl("background_terminated.jsonl"),
        ),
    ];
    let (mut live, cli) = started(&fake, rules).await;
    ping_left_running(&mut live).await;
    let stopping = live.stop_task(PING).await.unwrap();
    let (answer, _) = reply_of(&mut live, stopping).await;
    assert_eq!(answer, Ok(()));
    let sent = sent(&cli);
    let stops: Vec<(&str, &Value)> = sent
        .iter()
        .filter(|line| {
            line["method"]
                .as_str()
                .is_some_and(|m| m.starts_with("thread/backgroundTerminals/"))
        })
        .map(|line| (line["method"].as_str().unwrap(), &line["params"]))
        .collect();
    assert_eq!(
        stops,
        vec![
            ("thread/backgroundTerminals/list", &json!({"threadId": ID})),
            (
                "thread/backgroundTerminals/terminate",
                &json!({"threadId": ID, "processId": "6824"})
            ),
        ]
    );
}

/// The turn of `subagent_stop_turn.jsonl`: the subagent `/root/run_ping` still runs when the
/// main turn ends, then starts `ping -n 30`. Returns once all of it is read.
async fn subagent_left_running(live: &mut Box<dyn LiveSession>) {
    live.prompt(&Prompt::from("x")).await.unwrap();
    let events = turn(live).await;
    let at = events.len() - 2;
    let SessionEvent::Background { items } = &events[at] else {
        panic!("no background before the end: {events:?}");
    };
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, CHILD);
    assert_eq!(items[0].kind, BackgroundKind::Subagent);
    assert_eq!(items[0].description, "/root/run_ping");
    // The subagent's `ping -n 30` shows as the subagent.
    let rest = until(live, |e| matches!(e, SessionEvent::Quota { .. })).await;
    assert!(background_of(&rest).is_empty(), "{rest:?}");
}

fn subagent_turn(fake: &Fake) -> Vec<String> {
    let mut lines = fake.jsonl("subagent_stop_turn.jsonl");
    lines.push(marker());
    lines
}

#[tokio::test]
async fn live_background_subagents() {
    let fake = Fake::new();
    let (mut live, _cli) = started(&fake, vec![on("turn/start", subagent_turn(&fake))]).await;
    subagent_left_running(&mut live).await;
}

#[tokio::test]
async fn live_stop_a_subagent() {
    let fake = Fake::new();
    let rules = vec![
        on("turn/start", subagent_turn(&fake)),
        on(
            "turn/interrupt",
            fake.jsonl("subagent_stop_interrupt.jsonl"),
        ),
        on(
            "thread/backgroundTerminals/terminate",
            fake.jsonl("subagent_stop_terminate.jsonl"),
        ),
    ];
    let (mut live, cli) = started(&fake, rules).await;
    subagent_left_running(&mut live).await;
    let stopping = live.stop_task(CHILD).await.unwrap();
    let (answer, events) = reply_of(&mut live, stopping).await;
    assert_eq!(answer, Ok(()));
    assert_eq!(background_settled(&mut live, events).await, Vec::new());
    assert_eq!(
        requests_of(&cli, "turn/interrupt"),
        vec![json!({"threadId": CHILD, "turnId": "01a272c6-4811-7fd0-a56a-68146118dd62"})]
    );
    wait_sent(&cli, |line| {
        line["method"] == "thread/backgroundTerminals/terminate"
    })
    .await;
    assert_eq!(
        requests_of(&cli, "thread/backgroundTerminals/terminate"),
        vec![json!({"threadId": CHILD, "processId": "73821"})]
    );

    // The subagent's turn had already ended: stopped all the same.
    let fake = Fake::new();
    let rules = vec![
        on("turn/start", subagent_turn(&fake)),
        on(
            "turn/interrupt",
            vec![error_reply(-32600, "no active turn to interrupt")],
        ),
        on(
            "thread/backgroundTerminals/terminate",
            fake.jsonl("subagent_stop_terminate.jsonl"),
        ),
    ];
    let (mut live, cli) = started(&fake, rules).await;
    subagent_left_running(&mut live).await;
    let stopping = live.stop_task(CHILD).await.unwrap();
    assert_eq!(reply_of(&mut live, stopping).await.0, Ok(()));
    let terminate = wait_sent(&cli, |line| {
        line["method"] == "thread/backgroundTerminals/terminate"
    })
    .await;
    assert_eq!(
        terminate["params"],
        json!({"threadId": CHILD, "processId": "73821"})
    );

    let fake = Fake::new();
    let rules = vec![
        on("turn/start", subagent_turn(&fake)),
        on("turn/interrupt", vec![error_reply(-32603, "boom")]),
    ];
    let (mut live, _cli) = started(&fake, rules).await;
    subagent_left_running(&mut live).await;
    let stopping = live.stop_task(CHILD).await.unwrap();
    assert_eq!(
        reply_of(&mut live, stopping).await.0,
        Err(DriverError::Rejected("boom".to_string()))
    );
}

#[tokio::test]
async fn live_stop_unknown_task() {
    let fake = Fake::new();
    let (mut live, _cli) = started(&fake, vec![]).await;
    assert_eq!(
        live.stop_task("nope").await.err(),
        Some(DriverError::Rejected("no such background task".to_string()))
    );
}

const STOPPED_TURN: &str = "01a27253-2102-7223-ab85-b7540172ab19";
const STOPPED_PING: &str = "exec-cbcd38d6-0aff-47cc-b5d0-ce5f5102095d";

/// The lines the fake read from the first one with `method` on.
fn sent_from(cli: &Path, method: &str) -> Vec<Value> {
    let sent = sent(cli);
    let at = sent
        .iter()
        .position(|line| line["method"] == method)
        .unwrap_or_else(|| panic!("no {method} in {sent:?}"));
    sent[at..].to_vec()
}

/// `events`, and more read until one `matches` accepts unless `events` has one already.
async fn seen(
    live: &mut Box<dyn LiveSession>,
    mut events: Vec<SessionEvent>,
    matches: impl Fn(&SessionEvent) -> bool,
) -> Vec<SessionEvent> {
    if !events.iter().any(&matches) {
        events.extend(until(live, matches).await);
    }
    events
}

/// Reads on until `TurnEnded` unless `events` has it already.
async fn to_turn_end(
    live: &mut Box<dyn LiveSession>,
    mut events: Vec<SessionEvent>,
) -> Vec<SessionEvent> {
    if !events
        .iter()
        .any(|e| matches!(e, SessionEvent::TurnEnded(_)))
    {
        events.extend(turn(live).await);
    }
    events
}

/// The turn of `interrupt.jsonl`, read up to the start of its `ping -n 30`.
async fn ping_running(live: &mut Box<dyn LiveSession>) {
    live.prompt(&Prompt::from("x")).await.unwrap();
    until(live, |e| {
        matches!(e, SessionEvent::ToolCall { tool_call_id, .. } if tool_call_id == STOPPED_PING)
    })
    .await;
}

#[tokio::test]
async fn live_interrupt_stops_the_turns_commands() {
    let fake = Fake::new();
    let rules = vec![
        on("turn/start", fake.jsonl("interrupt.jsonl")),
        on("turn/interrupt", fake.jsonl("interrupt_reply.jsonl")),
        on(
            "thread/backgroundTerminals/terminate",
            vec![reply(&json!({"terminated": true}))],
        ),
    ];
    let (mut live, cli) = started(&fake, rules).await;
    ping_running(&mut live).await;
    let stopping = live.interrupt().await.unwrap();
    let (answer, events) = reply_of(&mut live, stopping).await;
    assert_eq!(answer, Ok(()));
    let events = to_turn_end(&mut live, events).await;
    assert_eq!(
        events.last(),
        Some(&SessionEvent::TurnEnded(TurnEnd::Interrupted))
    );
    // The command being stopped never shows as background.
    assert!(background_of(&events).is_empty(), "{events:?}");

    wait_sent(&cli, |line| {
        line["method"] == "thread/backgroundTerminals/terminate"
    })
    .await;
    let order: Vec<(String, Value)> = sent_from(&cli, "turn/interrupt")
        .into_iter()
        .map(|line| {
            (
                line["method"].as_str().unwrap().to_string(),
                line["params"].clone(),
            )
        })
        .collect();
    assert_eq!(
        order,
        vec![
            (
                "turn/interrupt".to_string(),
                json!({"threadId": ID, "turnId": STOPPED_TURN})
            ),
            (
                "thread/backgroundTerminals/terminate".to_string(),
                json!({"threadId": ID, "processId": "42926"})
            ),
        ]
    );
}

#[tokio::test]
async fn live_interrupt_cancels_requests_first() {
    let fake = Fake::new();
    // `interrupt_requests_*.jsonl`: the command approval is approval.jsonl:37 moved into this
    // turn, the question user_input_interrupt.jsonl:21 with its id changed to 1 (and the
    // `serverRequest/resolved` of :29 with it), by hand, so the two do not share an id.
    let mut replies = fake.jsonl("interrupt_requests_reply.jsonl");
    replies.push(marker());
    let rules = vec![
        on("turn/start", fake.jsonl("interrupt_requests_turn.jsonl")),
        on("turn/interrupt", replies),
    ];
    let (mut live, cli) = started(&fake, rules).await;
    live.prompt(&Prompt::from("x")).await.unwrap();
    let (_, first) = until_request(&mut live).await;
    let (_, second) = until_request(&mut live).await;
    assert_eq!(
        (first.request_id.as_str(), second.request_id.as_str()),
        ("c0", "c1")
    );

    let stopping = live.interrupt().await.unwrap();
    let (answer, events) = reply_of(&mut live, stopping).await;
    assert_eq!(answer, Ok(()));
    // The marker comes after the end of the turn and Codex's `serverRequest/resolved`.
    let events = seen(&mut live, events, |e| {
        matches!(e, SessionEvent::Quota { .. })
    })
    .await;
    let closed_events: Vec<&SessionEvent> = events
        .iter()
        .filter(|e| matches!(e, SessionEvent::RequestClosed { .. }))
        .collect();
    assert_eq!(
        closed_events,
        vec![
            &closed("c0", RequestOutcome::Cancelled, None),
            &closed("c1", RequestOutcome::Cancelled, None),
        ]
    );
    assert!(events.contains(&SessionEvent::TurnEnded(TurnEnd::Interrupted)));

    let after_turn = sent_from(&cli, "turn/start");
    assert_eq!(
        after_turn[1],
        json!({"jsonrpc": "2.0", "id": 0, "result": {"decision": "cancel"}})
    );
    assert_eq!(after_turn[2]["method"], "turn/interrupt");
    assert_eq!(
        after_turn[2]["params"],
        json!({"threadId": ID, "turnId": "01a272cb-fffd-71f1-b36d-aadfee07974d"})
    );
    // The question is not answered.
    assert_eq!(after_turn.len(), 3, "{after_turn:?}");
}

#[tokio::test]
async fn live_interrupt_replies() {
    for (line, expected) in [
        (error_reply(-32600, "no active turn to interrupt"), Ok(())),
        (
            error_reply(-32603, "boom"),
            Err(DriverError::Rejected("boom".to_string())),
        ),
    ] {
        let fake = Fake::new();
        let rules = vec![
            on("turn/start", turn_begins("t1")),
            on("turn/interrupt", vec![line]),
        ];
        let (mut live, _cli) = started(&fake, rules).await;
        live.prompt(&Prompt::from("x")).await.unwrap();
        assert_eq!(live.next_event().await, Some(SessionEvent::TurnStarted {}));
        let stopping = live.interrupt().await.unwrap();
        assert_eq!(reply_of(&mut live, stopping).await.0, expected);
    }
}

#[tokio::test]
async fn live_interrupt_keeps_what_it_could_not_stop() {
    for refusal in [
        reply(&json!({"terminated": false})),
        error_reply(-32603, "no such process"),
    ] {
        let fake = Fake::new();
        let rules = vec![
            on("turn/start", fake.jsonl("interrupt.jsonl")),
            on("turn/interrupt", fake.jsonl("interrupt_reply.jsonl")),
            on("thread/backgroundTerminals/terminate", vec![refusal]),
        ];
        let (mut live, _cli) = started(&fake, rules).await;
        ping_running(&mut live).await;
        let stopping = live.interrupt().await.unwrap();
        let (answer, events) = reply_of(&mut live, stopping).await;
        assert_eq!(answer, Ok(()));
        let events = to_turn_end(&mut live, events).await;
        // Events read before the answer arrived may already go past the end of the turn: the
        // end is looked for among them, and the background only after it.
        let end = events
            .iter()
            .position(|e| matches!(e, SessionEvent::TurnEnded(_)))
            .expect("to_turn_end reads up to the end of the turn");
        assert_eq!(
            events[end],
            SessionEvent::TurnEnded(TurnEnd::Interrupted),
            "{events:?}"
        );
        let items = background_settled(&mut live, events[end + 1..].to_vec()).await;
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, STOPPED_PING);
    }
}

#[tokio::test]
async fn live_interrupt_when_idle() {
    let fake = Fake::new();
    let (mut live, cli) = started(&fake, vec![]).await;
    let before = sent(&cli).len();
    let mut stopping = live.interrupt().await.unwrap();
    assert_eq!(stopping.try_recv(), Ok(Ok(())));
    assert_eq!(sent(&cli).len(), before);
}

#[tokio::test]
async fn live_interrupt_leaves_subagents() {
    let fake = Fake::new();
    let main_turn = "01a272b9-255e-7e52-964c-bb5be6af6b20";
    let child = "01a272b9-3567-7040-8956-fbc3ce931c28";
    let mut lines = fake.jsonl("subagent_bg_turn.jsonl");
    lines.push(marker());
    // Hand-written: Codex's answer to the Stop and the end of the main turn.
    let stopped = vec![reply(&json!({})), turn_ends(main_turn, "interrupted")];
    let rules = vec![on("turn/start", lines), on("turn/interrupt", stopped)];
    let (mut live, cli) = started(&fake, rules).await;
    live.prompt(&Prompt::from("x")).await.unwrap();
    until(&mut live, |e| matches!(e, SessionEvent::Quota { .. })).await;

    let stopping = live.interrupt().await.unwrap();
    let (answer, events) = reply_of(&mut live, stopping).await;
    assert_eq!(answer, Ok(()));
    let events = to_turn_end(&mut live, events).await;
    assert_eq!(
        events.last(),
        Some(&SessionEvent::TurnEnded(TurnEnd::Interrupted))
    );
    let lists = background_of(&events);
    assert_eq!(lists.len(), 1, "{events:?}");
    assert_eq!(lists[0].len(), 1);
    assert_eq!(lists[0][0].id, child);
    assert_eq!(lists[0][0].kind, BackgroundKind::Subagent);

    assert_eq!(
        requests_of(&cli, "turn/interrupt"),
        vec![json!({"threadId": ID, "turnId": main_turn})]
    );
    assert!(requests_of(&cli, "thread/backgroundTerminals/terminate").is_empty());
}

#[tokio::test]
async fn live_interrupt_leaves_child_requests() {
    let fake = Fake::new();
    let main_turn = "01a272c5-d115-7233-b008-bf9d1c8a4a32";
    // Hand-written: Codex's answer to the Stop and the end of the main turn.
    let stopped = vec![reply(&json!({})), turn_ends(main_turn, "interrupted")];
    let rules = vec![
        on("turn/start", fake.jsonl("requests_child_turn.jsonl")),
        on("turn/interrupt", stopped),
    ];
    let (mut live, cli) = started(&fake, rules).await;
    live.prompt(&Prompt::from("x")).await.unwrap();
    let (_, request) = until_request(&mut live).await;
    assert_eq!(request.request_id, "c0");
    assert_eq!(request.title, "/root/make_sub1: Run mkdir sub1");

    let stopping = live.interrupt().await.unwrap();
    let (answer, events) = reply_of(&mut live, stopping).await;
    assert_eq!(answer, Ok(()));
    let events = to_turn_end(&mut live, events).await;
    // Refused when the main turn ends, just before its end, so the subagent goes on (W38).
    assert_eq!(
        events[events.len() - 2..],
        [
            closed("c0", RequestOutcome::Cancelled, None),
            SessionEvent::TurnEnded(TurnEnd::Interrupted),
        ]
    );
    assert_eq!(
        answer_to(&cli, 0).await,
        json!({"jsonrpc": "2.0", "id": 0, "result": {"decision": "decline"}})
    );
    // The Stop itself went out with nothing before it: the child's request was left alone.
    let after_turn = sent_from(&cli, "turn/start");
    assert_eq!(after_turn[1]["method"], "turn/interrupt");
    assert_eq!(
        after_turn[1]["params"],
        json!({"threadId": ID, "turnId": main_turn})
    );
    assert_eq!(after_turn.len(), 3, "{after_turn:?}");
    assert_eq!(
        live.answer("c0", option("accept")).await,
        Err(DriverError::Protocol("no pending request c0".to_string()))
    );
}

#[tokio::test]
async fn live_turn_end_closes_child_questions() {
    let fake = Fake::new();
    let child = "01a272c5-e43e-7b12-853e-24ed8feade9f";
    let question = json!({
        "method": "item/tool/requestUserInput",
        "id": 0,
        "params": {
            "threadId": child,
            "turnId": "c-t1",
            "itemId": "call_1",
            "questions": [{"id": "q", "header": "Pick", "question": "Which?", "options": [{"label": "A"}]}],
        },
    })
    .to_string();
    let mut first = turn_begins("t1");
    first.extend([question, turn_ends("t1", "completed")]);
    let mut second = turn_begins("t2");
    second.push(turn_ends("t2", "completed"));
    let rules = vec![
        (r#""text":"second""#.to_string(), second),
        on("turn/start", first),
    ];
    let (mut live, cli) = started(&fake, rules).await;
    live.prompt(&Prompt::from("first")).await.unwrap();
    let events = turn(&mut live).await;
    assert_eq!(
        briefs(&events),
        vec![
            "turn_started".to_string(),
            format!("{:?}", events[1]),
            format!("{:?}", closed("c0", RequestOutcome::Cancelled, None)),
            "turn_ended Done".to_string(),
        ]
    );
    assert!(matches!(&events[1], SessionEvent::Request(r) if r.request_id == "c0"));
    // A question has no refusal: nothing answers it. A later turn's lines are read after
    // anything queued at the end of this one.
    live.prompt(&Prompt::from("second")).await.unwrap();
    turn(&mut live).await;
    let answers: Vec<Value> = sent(&cli)
        .into_iter()
        .filter(|line| line["id"] == 0 && line.get("method").is_none())
        .collect();
    assert!(answers.is_empty(), "{answers:?}");
}

#[tokio::test]
async fn live_refused_switch_goes_back() {
    let fake = Fake::new();
    // The first `turn/start` (with the switches) is refused, the next ones run.
    let mut accepted = turn_begins("t2");
    accepted.push(turn_ends("t2", "completed"));
    let rules = vec![
        (
            r#""sandboxPolicy""#.to_string(),
            vec![error_reply(-32600, "not allowed")],
        ),
        on("turn/start", accepted),
    ];
    let (mut live, cli) = started(&fake, rules).await;
    live.set_mode("full-access").await.unwrap();
    live.set_model("gpt-5.6-luna").await.unwrap();
    live.prompt(&Prompt::from("one")).await.unwrap();
    let events = turn(&mut live).await;
    let changed = |mode: &str, model: &str| {
        vec![
            SessionEvent::ModeChanged {
                mode: mode.to_string(),
            },
            SessionEvent::ModelChanged {
                model: model.to_string(),
            },
        ]
    };
    let mut expected = changed("full-access", "gpt-5.6-luna");
    expected.push(effort_changed(&LUNA, Some("medium")));
    // Back to what Codex took at the start, a model it does not list.
    expected.extend(changed("auto", "gpt-5.6-sol"));
    expected.push(effort_changed(&[], None));
    expected.extend([
        SessionEvent::TurnStarted {},
        SessionEvent::TurnEnded(TurnEnd::Error {
            message: "not allowed".to_string(),
        }),
    ]);
    assert_eq!(events, expected);

    live.prompt(&Prompt::from("two")).await.unwrap();
    assert_eq!(
        turn(&mut live).await.last(),
        Some(&SessionEvent::TurnEnded(TurnEnd::Done))
    );
    let starts = turn_starts(&cli);
    assert_eq!(starts.len(), 2);
    for key in ["approvalPolicy", "sandboxPolicy", "model"] {
        assert!(starts[1].get(key).is_none(), "{key}");
    }
}

#[tokio::test]
async fn live_refused_switch_keeps_a_newer_pick() {
    let fake = Fake::new();
    let mut accepted = turn_begins("t2");
    accepted.push(turn_ends("t2", "completed"));
    let rules = vec![
        (
            r#""approvalPolicy":"never""#.to_string(),
            vec![error_reply(-32600, "not allowed")],
        ),
        on("turn/start", accepted),
    ];
    let (mut live, cli) = started(&fake, rules).await;
    live.set_mode("full-access").await.unwrap();
    live.prompt(&Prompt::from("one")).await.unwrap();
    // Picked while the refused turn/start is on its way.
    live.set_mode("read-only").await.unwrap();
    let events = turn(&mut live).await;
    assert_eq!(
        events,
        vec![
            SessionEvent::ModeChanged {
                mode: "full-access".to_string()
            },
            SessionEvent::ModeChanged {
                mode: "read-only".to_string()
            },
            SessionEvent::TurnStarted {},
            SessionEvent::TurnEnded(TurnEnd::Error {
                message: "not allowed".to_string()
            }),
        ]
    );

    live.prompt(&Prompt::from("two")).await.unwrap();
    turn(&mut live).await;
    let starts = turn_starts(&cli);
    assert_eq!(starts[1]["approvalPolicy"], "on-request");
    assert_eq!(
        starts[1]["sandboxPolicy"],
        json!({"type": "readOnly", "networkAccess": false})
    );
}

#[tokio::test]
async fn live_refused_turn_without_a_switch_changes_nothing() {
    let fake = Fake::new();
    let rules = vec![on("turn/start", vec![error_reply(-32600, "busy")])];
    let (mut live, _cli) = started(&fake, rules).await;
    live.prompt(&Prompt::from("one")).await.unwrap();
    assert_eq!(
        turn(&mut live).await,
        vec![
            SessionEvent::TurnStarted {},
            SessionEvent::TurnEnded(TurnEnd::Error {
                message: "busy".to_string()
            }),
        ]
    );
}

#[test]
fn child_refusals_never_end_the_child_turn() {
    let params =
        json!({"threadId": "child", "mode": "form", "permissions": {"network": {"enabled": true}}});
    let cases = [
        (
            "item/commandExecution/requestApproval",
            Some(json!({"decision": "decline"})),
        ),
        (
            "item/fileChange/requestApproval",
            Some(json!({"decision": "decline"})),
        ),
        ("execCommandApproval", Some(json!({"decision": "denied"}))),
        ("applyPatchApproval", Some(json!({"decision": "denied"}))),
        (
            "mcpServer/elicitation/request",
            Some(json!({"action": "decline", "content": null, "_meta": null})),
        ),
        (
            "item/permissions/requestApproval",
            Some(json!({"permissions": {}, "scope": "turn"})),
        ),
        ("item/tool/requestUserInput", None),
    ];
    for (method, expected) in cases {
        assert_eq!(super::refusal(method, &params), expected, "{method}");
    }
}

/// This thread's `thread/name/updated` to `name`, as Codex sends it after `thread/name/set`.
fn name_updated(name: &str) -> String {
    note(
        "thread/name/updated",
        json!({"threadId": ID, "threadName": name}),
    )
}

/// The rename's `Reply`: `rename` must not say it is unsupported.
async fn renaming(live: &mut Box<dyn LiveSession>, title: &str) -> Reply {
    live.rename(title)
        .await
        .unwrap()
        .expect("Codex renames a running conversation")
}

fn titles(events: &[SessionEvent]) -> Vec<&SessionEvent> {
    events
        .iter()
        .filter(|event| matches!(event, SessionEvent::Title { .. }))
        .collect()
}

#[tokio::test]
async fn live_rename_sets_the_name() {
    let fake = Fake::new();
    let rules = vec![on(
        "thread/name/set",
        vec![reply(&json!({})), name_updated("新名字")],
    )];
    let (mut live, cli) = started(&fake, rules).await;

    let renamed = renaming(&mut live, "新名字").await;
    let (answer, events) = reply_of(&mut live, renamed).await;
    assert_eq!(answer, Ok(()));

    let set = request(&sent(&cli), "thread/name/set").clone();
    assert!(set["id"].is_u64(), "{set}");
    assert_eq!(
        set,
        json!({
            "jsonrpc": "2.0",
            "id": set["id"],
            "method": "thread/name/set",
            "params": {"threadId": ID, "name": "新名字"},
        })
    );
    let events = seen(&mut live, events, |e| {
        matches!(e, SessionEvent::Title { .. })
    })
    .await;
    assert_eq!(
        titles(&events),
        vec![&SessionEvent::Title {
            title: "新名字".to_string(),
            by_user: true,
        }]
    );
}

#[tokio::test]
async fn live_rename_error_is_rejected() {
    let fake = Fake::new();
    let rules = vec![on("thread/name/set", vec![error_reply(-32600, "bad")])];
    let (mut live, _cli) = started(&fake, rules).await;

    let renamed = renaming(&mut live, "x").await;
    let (answer, mut events) = reply_of(&mut live, renamed).await;
    assert_eq!(answer, Err(DriverError::Rejected("bad".to_string())));

    live.close().await;
    while let Some(event) = live.next_event().await {
        events.push(event);
    }
    assert!(titles(&events).is_empty(), "{events:?}");
}

#[tokio::test]
async fn live_rename_during_a_turn() {
    let fake = Fake::new();
    // The turn ends only after the rename is answered, so the rename lands inside it.
    let rules = vec![
        on("turn/start", turn_begins("t1")),
        on(
            "thread/name/set",
            vec![
                reply(&json!({})),
                name_updated("mid-turn"),
                turn_ends("t1", "completed"),
            ],
        ),
    ];
    let (mut live, cli) = started(&fake, rules).await;
    live.prompt(&Prompt::from("x")).await.unwrap();
    assert_eq!(live.next_event().await, Some(SessionEvent::TurnStarted {}));

    let renamed = renaming(&mut live, "mid-turn").await;
    let (answer, events) = reply_of(&mut live, renamed).await;
    assert_eq!(answer, Ok(()));
    let events = to_turn_end(&mut live, events).await;
    assert_eq!(
        events,
        vec![
            SessionEvent::Title {
                title: "mid-turn".to_string(),
                by_user: true,
            },
            SessionEvent::TurnEnded(TurnEnd::Done),
        ]
    );
    assert!(
        !methods(&sent(&cli)).contains(&"turn/interrupt"),
        "{:?}",
        sent(&cli)
    );
}

#[tokio::test]
async fn live_rename_after_exit() {
    let fake = Fake::new();
    let (mut live, _cli) = started(&fake, vec![]).await;
    live.kill();
    assert!(matches!(
        live.next_event().await,
        Some(SessionEvent::Exited { .. })
    ));
    assert!(matches!(live.rename("x").await, Err(DriverError::Exited)));

    // No rule for `thread/name/set`: the answer never comes before the exit.
    let fake = Fake::new();
    let (mut live, _cli) = started(&fake, vec![]).await;
    let renamed = renaming(&mut live, "x").await;
    live.kill();
    loop {
        match live.next_event().await {
            Some(SessionEvent::Exited { .. }) => break,
            Some(_) => {}
            None => panic!("ended without Exited"),
        }
    }
    assert!(renamed.await.is_err());
}

/// A rule for the `turn/steer` or `turn/start` that carries the message `prompt_id`.
fn on_message(method: &str, prompt_id: &str, out: Vec<String>) -> (String, Vec<String>) {
    // The fake looks for one text only, and the Hub writes a line's keys sorted: the method
    // and the params are next to each other, the message's id first among the params.
    let rule = format!(r#""method":"{method}","params":{{"clientUserMessageId":"{prompt_id}""#);
    (rule, out)
}

fn steer_accepted(turn: &str) -> String {
    reply(&json!({"turnId": turn}))
}

/// What Codex 0.180.0 prints when it reads the message `prompt_id`.
fn message_read(turn: &str, prompt_id: &str) -> Vec<String> {
    let params = json!({
        "threadId": ID,
        "turnId": turn,
        "item": {
            "type": "userMessage",
            "id": format!("item-{prompt_id}"),
            "clientId": prompt_id,
            "content": [{"type": "text", "text": "x", "text_elements": []}],
        },
    });
    vec![
        note("item/started", params.clone()),
        note("item/completed", params),
    ]
}

fn answer_text(turn: &str, item: &str, text: &str) -> String {
    note(
        "item/agentMessage/delta",
        json!({"threadId": ID, "turnId": turn, "itemId": item, "delta": text}),
    )
}

fn command_item(method: &str, status: &str) -> String {
    note(
        method,
        json!({
            "threadId": ID,
            "turnId": "t1",
            "item": {
                "type": "commandExecution",
                "id": "x1",
                "command": "ls",
                "commandActions": [{"type": "unknown", "command": "ls"}],
                "status": status,
                "exitCode": 0,
            },
        }),
    )
}

fn lines(parts: Vec<Vec<String>>) -> Vec<String> {
    parts.concat()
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

fn started_and(rest: Vec<SessionEvent>) -> Vec<SessionEvent> {
    let mut events = vec![SessionEvent::TurnStarted {}];
    events.extend(rest);
    events
}

/// The ids of the messages in the `method` lines the fake read, in order.
fn message_ids(cli: &Path, method: &str) -> Vec<Value> {
    requests_of(cli, method)
        .into_iter()
        .map(|params| params["clientUserMessageId"].clone())
        .collect()
}

/// Once this returns, the fake has read everything the Hub wrote before.
async fn all_written(live: &mut Box<dyn LiveSession>, cli: &Path) {
    let name = format!("mark-{}", sent(cli).len());
    live.rename(&name).await.unwrap();
    wait_sent(cli, |line| line["params"]["name"] == name).await;
}

const ENDED_UNREAD: &str = "Codex ended the turn before reading this";

#[tokio::test]
async fn live_add_prompt_steers_the_turn() {
    let fake = Fake::new();
    let read = |id: &str| lines(vec![vec![steer_accepted("t1")], message_read("t1", id)]);
    let rules = vec![
        on_message("turn/steer", "m0", read("m0")),
        on_message("turn/steer", "m1", read("m1")),
        on_message(
            "turn/steer",
            "m2",
            lines(vec![
                read("m2"),
                vec![
                    command_item("item/completed", "completed"),
                    turn_ends("t1", "completed"),
                ],
            ]),
        ),
        on(
            "turn/start",
            lines(vec![
                turn_begins("t1"),
                vec![command_item("item/started", "inProgress")],
            ]),
        ),
    ];
    let (mut live, cli) = started(&fake, rules).await;
    live.prompt(&Prompt::from("go")).await.unwrap();
    until(&mut live, |e| matches!(e, SessionEvent::ToolCall { .. })).await;
    for id in ["m0", "m1", "m2"] {
        live.add_prompt(id, &Prompt::from(format!("text of {id}").as_str()))
            .await
            .unwrap();
    }
    let events = turn(&mut live).await;
    assert_eq!(
        events[..3],
        [taken("m0", true), taken("m1", true), taken("m2", true)]
    );
    assert!(matches!(events[3], SessionEvent::ToolResult { .. }));
    assert_eq!(events[4..], [SessionEvent::TurnEnded(TurnEnd::Done)]);

    let expected: Vec<Value> = ["m0", "m1", "m2"]
        .iter()
        .map(|id| {
            json!({
                "threadId": ID,
                "expectedTurnId": "t1",
                "clientUserMessageId": id,
                "input": [{"type": "text", "text": format!("text of {id}"), "text_elements": []}],
            })
        })
        .collect();
    assert_eq!(requests_of(&cli, "turn/steer"), expected);
}

#[tokio::test]
async fn live_add_prompt_waits_for_the_turn() {
    let fake = Fake::new();
    let gate = fake.root.join("turn-started");
    let read = |id: &str| lines(vec![vec![steer_accepted("t1")], message_read("t1", id)]);
    let mut script = fake.rules(
        vec![
            on_message("turn/steer", "p1", read("p1")),
            on_message(
                "turn/steer",
                "p2",
                lines(vec![read("p2"), vec![turn_ends("t1", "completed")]]),
            ),
            on("turn/start", turn_begins("t1")),
        ],
        "linux",
    );
    script.waits = vec![(r#""turn/started""#.to_string(), gate.clone())];
    let cli = fake.codex_with(script);
    let mut live = fake.start(None).await.unwrap();
    assert_eq!(live.next_event().await, Some(ready()));

    live.prompt(&Prompt::from("go")).await.unwrap();
    live.add_prompt("p1", &Prompt::from("one")).await.unwrap();
    live.add_prompt("p2", &Prompt::from("two")).await.unwrap();
    live.rename("mark").await.unwrap();
    std::fs::write(&gate, "").unwrap();
    assert_eq!(
        turn(&mut live).await,
        started_and(vec![
            taken("p1", true),
            taken("p2", true),
            SessionEvent::TurnEnded(TurnEnd::Done),
        ])
    );
    let after_start = sent_from(&cli, "turn/start");
    assert_eq!(
        methods(&after_start),
        vec!["turn/start", "thread/name/set", "turn/steer", "turn/steer"]
    );
    assert_eq!(message_ids(&cli, "turn/steer"), vec!["p1", "p2"]);
}

#[tokio::test]
async fn live_add_prompt_waits_for_a_compaction() {
    for manual in [true, false] {
        let fake = Fake::new();
        let gate = fake.root.join("compacted");
        let mut compacting = fake.jsonl(if manual {
            "compact.jsonl"
        } else {
            "compact_auto_mid_turn.jsonl"
        });
        // Codex's own compaction leaves the turn running: it ends after the messages are read.
        let last = if manual {
            turn_ends("t2", "completed")
        } else {
            compacting.pop().unwrap()
        };
        let turn_id = if manual {
            "t2"
        } else {
            "01a27256-bc7d-7760-aa81-ebe3548476c0"
        };
        let read = |id: &str| {
            lines(vec![
                vec![steer_accepted(turn_id)],
                message_read(turn_id, id),
            ])
        };
        let mut script = fake.rules(
            vec![
                on_message(
                    "turn/start",
                    "p1",
                    lines(vec![turn_begins("t2"), message_read("t2", "p1")]),
                ),
                on_message("turn/steer", "p1", read("p1")),
                on_message("turn/steer", "p2", lines(vec![read("p2"), vec![last]])),
                on(
                    if manual {
                        "thread/compact/start"
                    } else {
                        "turn/start"
                    },
                    compacting,
                ),
            ],
            "linux",
        );
        script.waits = vec![(
            r#""item/completed","params":{"item":{"type":"contextCompaction""#.to_string(),
            gate.clone(),
        )];
        let cli = fake.codex_with(script);
        let mut live = fake.start(None).await.unwrap();
        assert_eq!(live.next_event().await, Some(ready()));

        if manual {
            live.run_command(&compact()).await.unwrap();
        } else {
            live.prompt(&Prompt::from("go")).await.unwrap();
        }
        until(&mut live, |e| {
            matches!(e, SessionEvent::CompactStarted { .. })
        })
        .await;
        live.add_prompt("p1", &Prompt::from("one")).await.unwrap();
        live.add_prompt("p2", &Prompt::from("two")).await.unwrap();
        live.rename("mark").await.unwrap();
        std::fs::write(&gate, "").unwrap();

        until(&mut live, |e| {
            matches!(e, SessionEvent::CompactEnded { ok: true })
        })
        .await;
        let done = SessionEvent::TurnEnded(TurnEnd::Done);
        if manual {
            assert_eq!(turn(&mut live).await, vec![done.clone()]);
            assert_eq!(
                turn(&mut live).await,
                started_and(vec![taken("p1", false), taken("p2", true), done])
            );
            assert_eq!(message_ids(&cli, "turn/start"), vec!["p1"]);
            assert_eq!(message_ids(&cli, "turn/steer"), vec!["p2"]);
            assert_eq!(
                methods(&sent_from(&cli, "thread/compact/start")),
                vec![
                    "thread/compact/start",
                    "thread/name/set",
                    "turn/start",
                    "turn/steer"
                ]
            );
        } else {
            assert_eq!(
                turn(&mut live).await,
                vec![taken("p1", true), taken("p2", true), done]
            );
            assert_eq!(message_ids(&cli, "turn/steer"), vec!["p1", "p2"]);
            assert_eq!(
                methods(&sent_from(&cli, "turn/start")),
                vec!["turn/start", "thread/name/set", "turn/steer", "turn/steer"]
            );
        }
    }
}

#[tokio::test]
async fn live_add_prompt_after_the_turn() {
    let fake = Fake::new();
    let mut rules = vec![on_message(
        "turn/start",
        "p1",
        lines(vec![
            turn_begins("t2"),
            message_read("t2", "p1"),
            vec![turn_ends("t2", "completed")],
        ]),
    )];
    rules.extend(quick_turns());
    let (mut live, cli) = started(&fake, rules).await;
    live.prompt(&Prompt::from("go")).await.unwrap();
    turn(&mut live).await;
    live.add_prompt("p1", &Prompt::from("one")).await.unwrap();
    assert_eq!(
        turn(&mut live).await,
        started_and(vec![
            taken("p1", false),
            SessionEvent::TurnEnded(TurnEnd::Done)
        ])
    );
    assert_eq!(
        turn_starts(&cli)[1],
        json!({
            "threadId": ID,
            "clientUserMessageId": "p1",
            "input": [{"type": "text", "text": "one", "text_elements": []}],
        })
    );
    assert!(requests_of(&cli, "turn/steer").is_empty());
}

#[tokio::test]
async fn live_steer_racing_the_end() {
    let refused = || error_reply(-32600, "no active turn to steer");
    let end = || turn_ends("t1", "completed");
    // Codex's refusal may overtake its `turn/completed`.
    for steered in [vec![end(), refused()], vec![refused(), end()]] {
        let fake = Fake::new();
        let rules = vec![
            on_message(
                "turn/start",
                "p1",
                lines(vec![
                    turn_begins("t2"),
                    message_read("t2", "p1"),
                    vec![turn_ends("t2", "completed")],
                ]),
            ),
            on_message("turn/steer", "p1", steered),
            on("turn/start", turn_begins("t1")),
        ];
        let (mut live, cli) = started(&fake, rules).await;
        live.prompt(&Prompt::from("go")).await.unwrap();
        assert_eq!(live.next_event().await, Some(SessionEvent::TurnStarted {}));
        live.add_prompt("p1", &Prompt::from("one")).await.unwrap();
        let done = SessionEvent::TurnEnded(TurnEnd::Done);
        assert_eq!(turn(&mut live).await, vec![done.clone()]);
        assert_eq!(
            turn(&mut live).await,
            started_and(vec![taken("p1", false), done])
        );
        assert_eq!(message_ids(&cli, "turn/steer"), vec!["p1"]);
        assert_eq!(
            message_ids(&cli, "turn/start"),
            vec![json!(null), json!("p1")]
        );
    }
}

#[tokio::test]
async fn live_refused_steer() {
    let fake = Fake::new();
    let rules = vec![
        // The one refusal recorded; the Hub never steers a compaction itself.
        on_message(
            "turn/steer",
            "p1",
            fake.jsonl("steer_compact_refused.jsonl"),
        ),
        on_message(
            "turn/steer",
            "p2",
            lines(vec![
                vec![steer_accepted("t1")],
                message_read("t1", "p2"),
                vec![answer_text("t1", "a1", "hi"), turn_ends("t1", "completed")],
            ]),
        ),
        on("turn/start", turn_begins("t1")),
    ];
    let (mut live, _cli) = started(&fake, rules).await;
    live.prompt(&Prompt::from("go")).await.unwrap();
    assert_eq!(live.next_event().await, Some(SessionEvent::TurnStarted {}));
    live.add_prompt("p1", &Prompt::from("one")).await.unwrap();
    live.add_prompt("p2", &Prompt::from("two")).await.unwrap();
    assert_eq!(
        turn(&mut live).await,
        vec![
            dropped("p1", Some("cannot steer a compact turn")),
            taken("p2", true),
            SessionEvent::Text {
                message_id: "a1".to_string(),
                delta: "hi".to_string()
            },
            SessionEvent::TurnEnded(TurnEnd::Done),
        ]
    );

    live.kill();
    assert!(matches!(
        live.next_event().await,
        Some(SessionEvent::Exited { .. })
    ));
    assert_eq!(
        live.add_prompt("p3", &Prompt::from("three")).await,
        Err(DriverError::Exited)
    );
    assert_eq!(live.next_event().await, None);
}

#[tokio::test]
async fn live_refused_turn_of_an_added_prompt() {
    let fake = Fake::new();
    let mut rules = vec![
        on_message("turn/start", "p1", vec![error_reply(-32603, "boom")]),
        on_message(
            "turn/start",
            "p2",
            lines(vec![
                turn_begins("t2"),
                message_read("t2", "p2"),
                vec![turn_ends("t2", "completed")],
            ]),
        ),
    ];
    rules.extend(quick_turns());
    let (mut live, _cli) = started(&fake, rules).await;
    live.prompt(&Prompt::from("go")).await.unwrap();
    turn(&mut live).await;
    live.add_prompt("p1", &Prompt::from("one")).await.unwrap();
    live.add_prompt("p2", &Prompt::from("two")).await.unwrap();
    assert_eq!(
        turn(&mut live).await,
        started_and(vec![
            dropped("p1", Some("boom")),
            SessionEvent::TurnEnded(TurnEnd::Error {
                message: "boom".to_string()
            }),
        ])
    );
    assert_eq!(
        turn(&mut live).await,
        started_and(vec![
            taken("p2", false),
            SessionEvent::TurnEnded(TurnEnd::Done)
        ])
    );
}

#[tokio::test]
async fn live_add_prompt_waits_for_an_answer() {
    let fake = Fake::new();
    let rules = vec![
        on_message("turn/steer", "p1", vec![steer_accepted("t1"), marker()]),
        (
            r#""decision":"accept""#.to_string(),
            lines(vec![
                vec![resolved(0)],
                message_read("t1", "p1"),
                vec![turn_ends("t1", "completed")],
            ]),
        ),
        on(
            "turn/start",
            lines(vec![turn_begins("t1"), vec![command_approval(0, "t1")]]),
        ),
    ];
    let (mut live, _cli) = started(&fake, rules).await;
    live.prompt(&Prompt::from("go")).await.unwrap();
    until_request(&mut live).await;
    live.add_prompt("p1", &Prompt::from("one")).await.unwrap();
    // The marker follows Codex's answer to the steer: nothing else came of it.
    assert!(matches!(
        live.next_event().await,
        Some(SessionEvent::Quota { .. })
    ));
    live.answer("c0", option("accept")).await.unwrap();
    assert_eq!(
        turn(&mut live).await,
        vec![
            closed("c0", RequestOutcome::Answered, Some("Allow once")),
            taken("p1", true),
            SessionEvent::TurnEnded(TurnEnd::Done),
        ]
    );
}

#[tokio::test]
async fn live_steer_leaves_a_switch_for_the_next_turn() {
    // The next turn is the core's, or one the adapter opens for a message.
    for added in [false, true] {
        let fake = Fake::new();
        let rules = vec![
            on_message(
                "turn/steer",
                "p1",
                lines(vec![
                    vec![steer_accepted("t1")],
                    message_read("t1", "p1"),
                    vec![turn_ends("t1", "completed")],
                ]),
            ),
            on("turn/start", turn_begins("t1")),
        ];
        let (mut live, cli) = started(&fake, rules).await;
        live.prompt(&Prompt::from("go")).await.unwrap();
        assert_eq!(live.next_event().await, Some(SessionEvent::TurnStarted {}));
        live.set_mode("read-only").await.unwrap();
        live.set_model("gpt-5.6-luna").await.unwrap();
        live.add_prompt("p1", &Prompt::from("one")).await.unwrap();
        turn(&mut live).await;
        if added {
            live.add_prompt("p2", &Prompt::from("two")).await.unwrap();
        } else {
            live.prompt(&Prompt::from("two")).await.unwrap();
        }
        assert_eq!(live.next_event().await, Some(SessionEvent::TurnStarted {}));

        let steers = requests_of(&cli, "turn/steer");
        assert_eq!(steers.len(), 1);
        let starts = turn_starts(&cli);
        assert_eq!(starts.len(), 2);
        for key in ["approvalPolicy", "sandboxPolicy", "model"] {
            assert!(steers[0].get(key).is_none(), "{key}");
            assert!(starts[0].get(key).is_none(), "{key}");
        }
        assert_eq!(starts[1]["approvalPolicy"], "on-request");
        assert_eq!(
            starts[1]["sandboxPolicy"],
            json!({"type": "readOnly", "networkAccess": false})
        );
        assert_eq!(starts[1]["model"], "gpt-5.6-luna");
    }
}

#[tokio::test]
async fn live_send_now_is_not_supported() {
    let fake = Fake::new();
    let (mut live, _cli) = started(&fake, vec![]).await;
    assert!(!live.can_send_now());
    assert!(matches!(
        live.send_now(false).await,
        Err(DriverError::Rejected(_))
    ));
}

#[tokio::test]
async fn live_add_prompt_after_the_answer() {
    let fake = Fake::new();
    let rules = vec![
        on_message(
            "turn/steer",
            "p1",
            lines(vec![
                vec![steer_accepted("t1")],
                message_read("t1", "p1"),
                vec![
                    answer_text("t1", "a2", "APPLE"),
                    turn_ends("t1", "completed"),
                ],
            ]),
        ),
        on(
            "turn/start",
            lines(vec![turn_begins("t1"), vec![answer_text("t1", "a1", "Hi")]]),
        ),
    ];
    let (mut live, cli) = started(&fake, rules).await;
    live.prompt(&Prompt::from("go")).await.unwrap();
    until(&mut live, |e| matches!(e, SessionEvent::Text { .. })).await;
    live.add_prompt("p1", &Prompt::from("one")).await.unwrap();
    assert_eq!(
        turn(&mut live).await,
        vec![
            taken("p1", true),
            SessionEvent::Text {
                message_id: "a2".to_string(),
                delta: "APPLE".to_string()
            },
            SessionEvent::TurnEnded(TurnEnd::Done),
        ]
    );
    all_written(&mut live, &cli).await;
    assert_eq!(message_ids(&cli, "turn/steer"), vec!["p1"]);
    assert_eq!(turn_starts(&cli).len(), 1);
}

#[tokio::test]
async fn live_accepted_but_never_read() {
    let end = || turn_ends("t1", "completed");
    let drop = dropped("p1", Some(ENDED_UNREAD));
    let done = SessionEvent::TurnEnded(TurnEnd::Done);
    // The answer may also come after the end of the turn, and so does the event then.
    for (steered, expected) in [
        (
            vec![steer_accepted("t1"), end()],
            [drop.clone(), done.clone()],
        ),
        (vec![end(), steer_accepted("t1")], [done, drop]),
    ] {
        let fake = Fake::new();
        let rules = vec![
            on_message("turn/steer", "p1", steered),
            on("turn/start", turn_begins("t1")),
        ];
        let (mut live, cli) = started(&fake, rules).await;
        live.prompt(&Prompt::from("go")).await.unwrap();
        assert_eq!(live.next_event().await, Some(SessionEvent::TurnStarted {}));
        live.add_prompt("p1", &Prompt::from("one")).await.unwrap();
        for event in expected {
            assert_eq!(live.next_event().await, Some(event));
        }
        all_written(&mut live, &cli).await;
        assert_eq!(message_ids(&cli, "turn/steer"), vec!["p1"]);
        assert_eq!(turn_starts(&cli).len(), 1);
    }
}

/// Codex starting to compact by itself in turn `t1`: it takes no message from here on.
fn auto_compaction_begins() -> String {
    note(
        "item/started",
        json!({"threadId": ID, "turnId": "t1", "item": {"type": COMPACTION, "id": "k1"}}),
    )
}

/// A conversation in turn `t1` with `m1` accepted but unread and `m2` kept by the adapter;
/// Codex answers a Stop with `stopped`.
async fn unread_two(
    fake: &Fake,
    stopped: Vec<String>,
    more: Vec<(String, Vec<String>)>,
) -> (Box<dyn LiveSession>, PathBuf) {
    let mut rules = vec![
        on_message(
            "turn/steer",
            "m1",
            vec![steer_accepted("t1"), auto_compaction_begins()],
        ),
        on("turn/interrupt", stopped),
    ];
    rules.extend(more);
    rules.push(on("turn/start", turn_begins("t1")));
    let (mut live, cli) = started(fake, rules).await;
    live.prompt(&Prompt::from("go")).await.unwrap();
    assert_eq!(live.next_event().await, Some(SessionEvent::TurnStarted {}));
    live.add_prompt("m1", &Prompt::from("one")).await.unwrap();
    until(&mut live, |e| {
        matches!(e, SessionEvent::CompactStarted { .. })
    })
    .await;
    live.add_prompt("m2", &Prompt::from("two")).await.unwrap();
    (live, cli)
}

#[tokio::test]
async fn live_interrupt_drops_unread() {
    // Also when the turn ends by itself just before the Stop reaches it.
    for (stopped, end) in [
        (
            vec![reply(&json!({})), turn_ends("t1", "interrupted")],
            TurnEnd::Interrupted,
        ),
        (
            vec![
                turn_ends("t1", "completed"),
                error_reply(-32600, "no active turn to interrupt"),
            ],
            TurnEnd::Done,
        ),
    ] {
        let fake = Fake::new();
        let (mut live, cli) = unread_two(&fake, stopped, vec![]).await;
        let stopping = live.interrupt().await.unwrap();
        let (answer, events) = reply_of(&mut live, stopping).await;
        assert_eq!(answer, Ok(()));
        assert_eq!(
            to_turn_end(&mut live, events).await,
            vec![
                dropped("m1", None),
                dropped("m2", None),
                SessionEvent::TurnEnded(end),
            ]
        );
        all_written(&mut live, &cli).await;
        assert_eq!(message_ids(&cli, "turn/steer"), vec!["m1"]);
        assert_eq!(turn_starts(&cli).len(), 1);
    }
}

#[tokio::test]
async fn live_read_just_before_the_stop() {
    let fake = Fake::new();
    let stopped = lines(vec![
        vec![reply(&json!({}))],
        message_read("t1", "m1"),
        vec![turn_ends("t1", "interrupted")],
    ]);
    let (mut live, _cli) = unread_two(&fake, stopped, vec![]).await;
    let _stopping = live.interrupt().await.unwrap();
    assert_eq!(
        turn(&mut live).await,
        vec![
            taken("m1", true),
            dropped("m2", None),
            SessionEvent::TurnEnded(TurnEnd::Interrupted),
        ]
    );
}

/// A conversation whose `turn/started` waits for the returned file, Stop asked for before it
/// with `p1` kept; Codex answers the Stop with `stopped`.
async fn stopped_before_the_turn(
    fake: &Fake,
    stopped: Vec<String>,
) -> (Box<dyn LiveSession>, PathBuf, PathBuf, Reply) {
    let gate = fake.root.join("turn-started");
    let mut script = fake.rules(
        vec![
            on("turn/interrupt", stopped),
            on_message(
                "turn/steer",
                "p1",
                lines(vec![
                    vec![steer_accepted("t1")],
                    message_read("t1", "p1"),
                    vec![turn_ends("t1", "completed")],
                ]),
            ),
            on("turn/start", turn_begins("t1")),
        ],
        "linux",
    );
    script.waits = vec![(r#""turn/started""#.to_string(), gate.clone())];
    let cli = fake.codex_with(script);
    let mut live = fake.start(None).await.unwrap();
    assert_eq!(live.next_event().await, Some(ready()));
    live.prompt(&Prompt::from("go")).await.unwrap();
    live.add_prompt("p1", &Prompt::from("one")).await.unwrap();
    let stopping = live.interrupt().await.unwrap();
    (live, cli, gate, stopping)
}

#[tokio::test]
async fn live_interrupt_before_the_turn_starts() {
    let fake = Fake::new();
    let stopped = vec![reply(&json!({})), turn_ends("t1", "interrupted")];
    let (mut live, cli, gate, stopping) = stopped_before_the_turn(&fake, stopped).await;
    std::fs::write(&gate, "").unwrap();
    let (answer, events) = reply_of(&mut live, stopping).await;
    assert_eq!(answer, Ok(()));
    assert_eq!(
        to_turn_end(&mut live, events).await,
        started_and(vec![
            dropped("p1", None),
            SessionEvent::TurnEnded(TurnEnd::Interrupted),
        ])
    );
    all_written(&mut live, &cli).await;
    assert!(requests_of(&cli, "turn/steer").is_empty());
    assert_eq!(turn_starts(&cli).len(), 1);
}

#[tokio::test]
async fn live_failed_interrupt_keeps_unread() {
    let refused = || error_reply(-32603, "boom");
    let boom = Err(DriverError::Rejected("boom".to_string()));
    let done = SessionEvent::TurnEnded(TurnEnd::Done);

    // One Codex had accepted is read as if there had been no Stop, one kept goes out as soon as
    // Codex takes it.
    let fake = Fake::new();
    let stopped = lines(vec![
        vec![refused()],
        message_read("t1", "m1"),
        vec![note(
            "item/completed",
            json!({"threadId": ID, "turnId": "t1", "item": {"type": COMPACTION, "id": "k1"}}),
        )],
    ]);
    let read = on_message(
        "turn/steer",
        "m2",
        lines(vec![
            vec![steer_accepted("t1")],
            message_read("t1", "m2"),
            vec![turn_ends("t1", "completed")],
        ]),
    );
    let (mut live, _cli) = unread_two(&fake, stopped, vec![read]).await;
    let stopping = live.interrupt().await.unwrap();
    let (answer, events) = reply_of(&mut live, stopping).await;
    assert_eq!(answer, boom);
    assert_eq!(
        to_turn_end(&mut live, events).await,
        vec![
            taken("m1", true),
            SessionEvent::CompactEnded { ok: true },
            taken("m2", true),
            done.clone(),
        ]
    );

    // One held back only by the Stop goes out when the Stop fails.
    let fake = Fake::new();
    let (mut live, _cli, gate, stopping) = stopped_before_the_turn(&fake, vec![refused()]).await;
    std::fs::write(&gate, "").unwrap();
    let (answer, events) = reply_of(&mut live, stopping).await;
    assert_eq!(answer, boom);
    assert_eq!(
        to_turn_end(&mut live, events).await,
        started_and(vec![taken("p1", true), done])
    );
}

#[tokio::test]
async fn live_interrupt_between_turns() {
    let fake = Fake::new();
    let gate = fake.root.join("steer-answered");
    // Codex ends the turn first and refuses the steer only once the Stop is done.
    let mut script = fake.rules(
        vec![
            on_message(
                "turn/steer",
                "p1",
                vec![
                    turn_ends("t1", "completed"),
                    error_reply(-32600, "no active turn to steer"),
                    marker(),
                ],
            ),
            on("turn/start", turn_begins("t1")),
        ],
        "linux",
    );
    script.waits = vec![("no active turn to steer".to_string(), gate.clone())];
    let cli = fake.codex_with(script);
    let mut live = fake.start(None).await.unwrap();
    assert_eq!(live.next_event().await, Some(ready()));
    live.prompt(&Prompt::from("go")).await.unwrap();
    assert_eq!(live.next_event().await, Some(SessionEvent::TurnStarted {}));
    live.add_prompt("p1", &Prompt::from("one")).await.unwrap();
    assert_eq!(
        live.next_event().await,
        Some(SessionEvent::TurnEnded(TurnEnd::Done))
    );
    live.add_prompt("p2", &Prompt::from("two")).await.unwrap();

    let mut stopping = live.interrupt().await.unwrap();
    assert_eq!(stopping.try_recv(), Ok(Ok(())));
    assert_eq!(live.next_event().await, Some(dropped("p1", None)));
    assert_eq!(live.next_event().await, Some(dropped("p2", None)));
    std::fs::write(&gate, "").unwrap();
    // The marker follows the late refusal: nothing else came of it.
    assert!(matches!(
        live.next_event().await,
        Some(SessionEvent::Quota { .. })
    ));
    all_written(&mut live, &cli).await;
    assert_eq!(message_ids(&cli, "turn/steer"), vec!["p1"]);
    assert_eq!(turn_starts(&cli).len(), 1);
}

#[tokio::test]
async fn live_pictures_go_before_the_text() {
    let fake = Fake::new();
    // The turn starts only once a rename is asked for, so the message in between is kept.
    let turn = json!({"method": "turn/started",
        "params": {"threadId": ID, "turn": {"id": "t1"}}});
    let rules = vec![on(
        "thread/name/set",
        vec![reply(&json!({})), turn.to_string()],
    )];
    let (mut live, cli) = started(&fake, rules).await;
    let input = |text: &str| {
        json!([
            {"type": "image", "url": "data:image/png;base64,AAAA"},
            {"type": "image", "url": "data:image/jpeg;base64,BBBB"},
            {"type": "text", "text": text, "text_elements": []},
        ])
    };

    let prompt = with_two_pictures("what is this");
    live.prompt(&prompt).await.unwrap();
    let sent = wait_sent(&cli, |line| line["method"] == "turn/start").await;
    assert_eq!(sent["params"]["input"], input(&prompt.text));

    // Kept until the turn has started, and with nothing typed.
    let prompt = with_two_pictures("");
    live.add_prompt("p2", &prompt).await.unwrap();
    let _renamed = live.rename("x").await.unwrap();
    assert_eq!(live.next_event().await, Some(SessionEvent::TurnStarted {}));
    // Reading on writes what is due.
    let sent = tokio::select! {
        event = live.next_event() => panic!("{event:?}"),
        sent = wait_sent(&cli, |line| line["method"] == "turn/steer") => sent,
    };
    assert_eq!(sent["params"]["input"], input(&prompt.text));
    assert_eq!(sent["params"]["clientUserMessageId"], "p2");
}

/// The params of `method` a start sends, with and without the Hub's MCP endpoint, when some
/// plugins are switched: `config.plugins` is there, and the rest is as without switches.
async fn assert_switches_plugins(resume: Option<&str>, method: &str) {
    let fake = Fake::new();
    let on_and_off = plugin_switches(&fake.root);
    let none = PluginSwitches {
        switches: Default::default(),
        ..on_and_off.clone()
    };
    for agent_mcp in [None, Some(fake.agent_mcp())] {
        let mut params = Vec::new();
        for plugins in [None, Some(none.clone()), Some(on_and_off.clone())] {
            let cli = fake.codex(vec![]);
            let _live = fake
                .start_switched(resume, agent_mcp.clone(), plugins)
                .await
                .unwrap();
            params.push(request(&sent(&cli), method)["params"].clone());
        }
        let [without, empty, switched] = &params[..] else {
            unreachable!()
        };
        assert_eq!(without["config"].get("plugins"), None);
        assert_eq!(empty, without);
        let mut expected = without.clone();
        expected["config"]["plugins"] = json!({
            "jira@alweice-hub-1a2b": {"enabled": false},
            "jenkins@alweice-hub-1a2b": {"enabled": true},
        });
        assert_eq!(*switched, expected);
    }
}

#[tokio::test]
async fn live_start_switches_plugins() {
    assert_switches_plugins(None, "thread/start").await;
}

#[tokio::test]
async fn live_resume_switches_plugins() {
    assert_switches_plugins(Some(ID), "thread/resume").await;
}

#[tokio::test]
async fn live_plugins_leave_the_project_alone() {
    let fake = Fake::new();
    fake.codex(vec![]);
    write_project_settings(&fake.work);
    let before = tree(&fake.work);
    let plugins = plugin_switches(&fake.root);
    let _live = fake
        .start_switched(None, None, Some(plugins))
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
    let cli = fake.codex(Vec::new());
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
