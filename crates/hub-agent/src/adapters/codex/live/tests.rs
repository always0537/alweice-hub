//! The running Codex conversation against a fake `codex` (`write_recording_cli`), its answers
//! cut from what Codex 0.149.1 printed (`tests/fixtures/codex/live/`).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hub_platform::testing::{CliScript, read_recording, write_failing_cli, write_recording_cli};
use serde_json::{Value, json};
use tempfile::TempDir;

use super::super::{Codex, rollout};
use crate::session::{
    AgentCtx, AgentMcpSpec, Choice, DriverError, LiveSession, SessionEvent, StartSpec,
};
use crate::{AgentEnv, AgentKind};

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

    /// Where `__ROLLOUT__` points: a record in the default account's `sessions` folder.
    fn rollout(&self) -> PathBuf {
        self.home
            .join(".codex")
            .join("sessions")
            .join("2026")
            .join("12")
            .join("14")
            .join("rollout-x.jsonl")
    }

    /// A fixture of `tests/fixtures/codex/live/` with its placeholders filled in.
    fn fixture(&self, name: &str) -> String {
        self.fixture_with(name, &self.rollout())
    }

    fn fixture_with(&self, name: &str, rollout: &Path) -> String {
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
            .replace("__ROLLOUT__", &in_json(rollout))
    }

    fn json(&self, name: &str) -> Value {
        serde_json::from_str(&self.fixture(name)).unwrap()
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
        let env = self.env();
        let ctx = AgentCtx {
            env: &env,
            dir: None,
        };
        let spec = StartSpec {
            cwd: self.work.clone(),
            resume: resume.map(str::to_string),
            agent_mcp,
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
            "default_tools_approval_mode": "prompt",
            "tools": {"render_html": {"approval_mode": "approve"}},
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
    let record = fake.rollout();
    std::fs::create_dir_all(record.parent().unwrap()).unwrap();
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/codex/rollouts/turn_command.jsonl"),
        &record,
    )
    .unwrap();
    let cli = fake.codex(vec![]);
    let mut live = fake.start(Some(ID)).await.unwrap();

    let items = rollout::read(&record, &fake.work).unwrap();
    assert!(!items.is_empty());
    assert_eq!(
        live.next_event().await,
        Some(SessionEvent::History { items })
    );
    assert_eq!(live.next_event().await, Some(ready()));
    let sent = sent(&cli);
    assert_eq!(
        methods(&sent),
        vec!["initialize", "initialized", "thread/resume", "model/list"]
    );
    let mut expected = plain_thread_params(&fake);
    expected["threadId"] = json!(ID);
    assert_eq!(request(&sent, "thread/resume")["params"], expected);
}

#[tokio::test]
async fn live_resume_without_a_readable_record() {
    let fake = Fake::new();
    let outside = fake.root.join("elsewhere").join("rollout-x.jsonl");
    std::fs::create_dir_all(outside.parent().unwrap()).unwrap();
    std::fs::write(&outside, "").unwrap();
    // Not under `sessions`, then under it but missing.
    for record in [outside, fake.rollout()] {
        let resume = fake.fixture_with("thread_resume.json", &record);
        let resume = resume.trim();
        let rules = vec![on(
            "thread/resume",
            vec![format!(r#"{{"id":{{{{id}}}},"result":{resume}}}"#)],
        )];
        fake.codex(rules);
        let mut live = fake.start(Some(ID)).await.unwrap();
        assert_eq!(
            live.next_event().await,
            Some(SessionEvent::History { items: vec![] })
        );
        assert_eq!(live.next_event().await, Some(ready()));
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
