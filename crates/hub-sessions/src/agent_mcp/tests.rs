use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use tokio::sync::watch;

use super::*;
use hub_live::testing::asker;
use hub_live::tool::{Approved, Called, Decision};

struct FakeTool {
    name: &'static str,
    auto_allow: bool,
    has_guide: bool,
    only_of_schedules: bool,
    prepare: Result<PathBuf, String>,
    outcome: Mutex<ToolOutcome>,
    prepared: Mutex<Vec<ToolContext>>,
    calls: Mutex<Vec<(ToolContext, Value)>>,
}

impl FakeTool {
    fn new(name: &'static str) -> FakeTool {
        FakeTool {
            name,
            auto_allow: true,
            has_guide: true,
            only_of_schedules: false,
            prepare: Ok(PathBuf::from(format!("/drafts/{name}"))),
            outcome: Mutex::new(ToolOutcome::Ok("done".to_string())),
            prepared: Mutex::default(),
            calls: Mutex::default(),
        }
    }

    fn guide(name: &str) -> String {
        format!("## {name}\n\nUse {name} when asked.")
    }
}

#[async_trait::async_trait]
impl AgentTool for FakeTool {
    fn name(&self) -> &'static str {
        self.name
    }

    fn description(&self) -> &'static str {
        "A tool for the tests."
    }

    fn input_schema(&self) -> Value {
        json!({"type": "object", "properties": {"a": {"type": "number"}}})
    }

    fn auto_allow(&self) -> bool {
        self.auto_allow
    }

    fn is_given(&self, ctx: &ToolContext) -> bool {
        ctx.opened_by_schedule || !self.only_of_schedules
    }

    fn prepare(&self, ctx: &ToolContext) -> Result<ToolPrep, ToolError> {
        self.prepared.lock().unwrap().push(ctx.clone());
        match &self.prepare {
            Ok(dir) => Ok(ToolPrep {
                extra_dirs: vec![dir.clone()],
                guide: self.has_guide.then(|| FakeTool::guide(self.name)),
            }),
            Err(reason) => Err(ToolError(reason.clone())),
        }
    }

    async fn call(&self, ctx: &ToolContext, args: Value) -> ToolOutcome {
        self.calls.lock().unwrap().push((ctx.clone(), args));
        self.outcome.lock().unwrap().clone()
    }
}

struct Setup {
    _dir: tempfile::TempDir,
    data: PathBuf,
    cwd: PathBuf,
    log: Log,
}

fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let cwd = dir.path().join("work");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(&cwd).unwrap();
    let log = Log::new(&data);
    Setup {
        _dir: dir,
        data,
        cwd,
        log,
    }
}

fn mcp(s: &Setup, tools: Vec<Arc<dyn AgentTool>>) -> AgentMcp {
    AgentMcp::new(
        s.data.clone(),
        7801,
        "9.9.9".to_string(),
        s.log.clone(),
        tools,
    )
}

fn log_text(log: &Log) -> String {
    std::fs::read_to_string(log.path()).unwrap_or_default()
}

fn ctx(s: &Setup, session: &str) -> ToolContext {
    ToolContext {
        session: session.to_string(),
        cwd: s.cwd.clone(),
        data_dir: s.data.clone(),
        opened_by_schedule: false,
    }
}

fn guide_path(data: &Path, session: &str) -> PathBuf {
    data.join("agent-guides").join(format!("{session}.md"))
}

#[test]
fn prepare_launch_gives_a_ticket() {
    for auto_allow in [true, false] {
        let s = setup();
        let mut fake = FakeTool::new("fake_tool");
        fake.auto_allow = auto_allow;
        let fake = Arc::new(fake);
        let m = mcp(&s, vec![fake.clone()]);
        let ticket = block_on(m.prepare_launch(asker("S1", &s.cwd), None, None, false));

        assert_eq!(ticket.key.len(), 64);
        assert!(
            ticket
                .key
                .chars()
                .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c)),
            "{}",
            ticket.key
        );
        assert_eq!(ticket.mcp_url, "http://127.0.0.1:7801/mcp");
        assert_eq!(ticket.guide_file, guide_path(&s.data, "S1"));
        assert_eq!(
            std::fs::read_to_string(&ticket.guide_file).unwrap(),
            ticket.guide_text
        );
        assert_eq!(
            ticket.guide_text,
            format!("{GUIDE_HEADER}\n\n{}\n", FakeTool::guide("fake_tool"))
        );
        assert!(ticket.guide_text.starts_with(
            "# Alweice Hub\n\nThis session runs inside Alweice Hub, and the user often reads the \
             conversation on a phone. The\nalweice-hub MCP server gives you tools; how to use each \
             one is in its description. When to use\nthem without being asked is below.\n\n"
        ));
        assert_eq!(ticket.extra_dirs, vec![PathBuf::from("/drafts/fake_tool")]);
        assert_eq!(ticket.tools, vec!["fake_tool".to_string()]);
        let expected_allow: Vec<String> = if auto_allow {
            vec!["fake_tool".to_string()]
        } else {
            vec![]
        };
        assert_eq!(ticket.auto_allow, expected_allow);
        assert!(m.active_sessions().contains("S1"));
        assert_eq!(*fake.prepared.lock().unwrap(), vec![ctx(&s, "S1")]);
        assert!(!format!("{ticket:?}").contains(&ticket.key));
    }
}

#[test]
fn an_old_ticket_does_not_revoke_a_new_one() {
    let s = setup();
    let m = mcp(&s, vec![Arc::new(FakeTool::new("fake_tool"))]);
    let first = block_on(m.prepare_launch(asker("S1", &s.cwd), None, None, false));
    std::fs::write(&first.guide_file, "written by the first launch").unwrap();
    let second = block_on(m.prepare_launch(asker("S1", &s.cwd), None, None, false));
    assert_ne!(first.key, second.key);

    drop(first);
    assert_eq!(
        std::fs::read_to_string(guide_path(&s.data, "S1")).unwrap(),
        second.guide_text
    );
    assert!(m.active_sessions().contains("S1"));

    drop(second);
    assert!(!guide_path(&s.data, "S1").exists());
    assert!(!m.active_sessions().contains("S1"));
}

#[test]
fn a_tool_that_fails_to_prepare_is_left_out() {
    let s = setup();
    let mut broken = FakeTool::new("broken_tool");
    broken.prepare = Err("no drafts folder".to_string());
    let m = mcp(
        &s,
        vec![Arc::new(broken), Arc::new(FakeTool::new("fake_tool"))],
    );
    let before = log_text(&s.log).lines().count();
    let ticket = block_on(m.prepare_launch(asker("S1", &s.cwd), None, None, false));

    assert_eq!(ticket.tools, vec!["fake_tool".to_string()]);
    assert_eq!(ticket.auto_allow, vec!["fake_tool".to_string()]);
    assert_eq!(ticket.extra_dirs, vec![PathBuf::from("/drafts/fake_tool")]);
    assert_eq!(
        ticket.guide_text,
        format!("{GUIDE_HEADER}\n\n{}\n", FakeTool::guide("fake_tool"))
    );
    assert!(!ticket.guide_text.contains("broken_tool"));
    let log = log_text(&s.log);
    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(lines.len(), before + 1, "{log}");
    let line = lines.last().unwrap();
    assert!(
        line.contains("broken_tool") && line.contains("no drafts folder"),
        "{line}"
    );
    assert!(!log.contains(&ticket.key));
    assert!(m.active_sessions().contains("S1"));
}

#[test]
fn a_tool_without_a_guide_part_is_mounted_without_one() {
    let s = setup();
    let mut quiet = FakeTool::new("quiet_tool");
    quiet.has_guide = false;
    let m = mcp(
        &s,
        vec![Arc::new(quiet), Arc::new(FakeTool::new("fake_tool"))],
    );
    let ticket = block_on(m.prepare_launch(asker("S1", &s.cwd), None, None, false));

    assert_eq!(
        ticket.tools,
        vec!["quiet_tool".to_string(), "fake_tool".to_string()]
    );
    assert_eq!(
        ticket.extra_dirs,
        vec![
            PathBuf::from("/drafts/quiet_tool"),
            PathBuf::from("/drafts/fake_tool")
        ]
    );
    assert_eq!(
        ticket.guide_text,
        format!("{GUIDE_HEADER}\n\n{}\n", FakeTool::guide("fake_tool"))
    );

    let s = setup();
    let mut quiet = FakeTool::new("quiet_tool");
    quiet.has_guide = false;
    let m = mcp(&s, vec![Arc::new(quiet)]);
    let ticket = block_on(m.prepare_launch(asker("S1", &s.cwd), None, None, false));
    assert_eq!(ticket.tools, vec!["quiet_tool".to_string()]);
    assert_eq!(ticket.guide_text, format!("{GUIDE_HEADER}\n"));
    assert_eq!(
        std::fs::read_to_string(&ticket.guide_file).unwrap(),
        ticket.guide_text
    );
}

#[test]
fn a_guide_that_cannot_be_written_mounts_nothing() {
    let s = setup();
    let m = mcp(&s, vec![Arc::new(FakeTool::new("fake_tool"))]);
    std::fs::write(s.data.join("agent-guides"), "in the way").unwrap();
    let before = log_text(&s.log).lines().count();
    let ticket = block_on(m.prepare_launch(asker("S1", &s.cwd), None, None, false));

    assert!(ticket.tools.is_empty());
    assert!(ticket.extra_dirs.is_empty());
    assert!(ticket.auto_allow.is_empty());
    assert_eq!(ticket.guide_text, "");
    let log = log_text(&s.log);
    assert_eq!(log.lines().count(), before + 1, "{log}");
    assert!(!log.contains(&ticket.key));
    assert!(m.active_sessions().contains("S1"));
}

#[test]
fn new_removes_old_guides() {
    let s = setup();
    let guides = s.data.join("agent-guides");
    std::fs::create_dir_all(&guides).unwrap();
    std::fs::write(guides.join("old.md"), "an old guide").unwrap();
    let _m = mcp(&s, vec![Arc::new(FakeTool::new("fake_tool"))]);
    assert!(!guides.exists());
}

#[test]
fn no_tools_mount_nothing() {
    let s = setup();
    let m = mcp(&s, Vec::new());
    let ticket = block_on(m.prepare_launch(asker("S1", &s.cwd), None, None, false));

    assert!(ticket.tools.is_empty());
    assert!(ticket.extra_dirs.is_empty());
    assert!(ticket.auto_allow.is_empty());
    assert_eq!(ticket.guide_text, "");
    assert!(!ticket.guide_file.exists());
    assert!(m.active_sessions().contains("S1"));
}

fn request(method: &str, params: Value) -> Vec<u8> {
    json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params})
        .to_string()
        .into_bytes()
}

fn block_on<F: std::future::Future>(f: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(f)
}

#[test]
fn tools_are_listed_and_called() {
    let s = setup();
    let fake = Arc::new(FakeTool::new("fake_tool"));
    let mut broken = FakeTool::new("broken_tool");
    broken.prepare = Err("no drafts folder".to_string());
    let m = mcp(&s, vec![fake.clone(), Arc::new(broken)]);
    let ticket = block_on(m.prepare_launch(asker("S1", &s.cwd), None, None, false));
    let key = Some(ticket.key.as_str());

    let (status, body) = block_on(m.answer(key, &request("tools/list", json!({}))));
    assert_eq!(status, 200);
    assert_eq!(
        body.unwrap()["result"],
        json!({"tools": [{
            "name": "fake_tool",
            "description": "A tool for the tests.",
            "inputSchema": {"type": "object", "properties": {"a": {"type": "number"}}},
        }]})
    );

    let call = request(
        "tools/call",
        json!({"name": "fake_tool", "arguments": {"a": 1}}),
    );
    let (status, body) = block_on(m.answer(key, &call));
    assert_eq!(status, 200);
    assert_eq!(
        body.unwrap()["result"],
        json!({"content": [{"type": "text", "text": "done"}]})
    );
    assert_eq!(
        *fake.calls.lock().unwrap(),
        vec![(ctx(&s, "S1"), json!({"a": 1}))]
    );

    *fake.outcome.lock().unwrap() = ToolOutcome::Err("bad".to_string());
    let (_, body) = block_on(m.answer(key, &call));
    assert_eq!(
        body.unwrap()["result"],
        json!({"content": [{"type": "text", "text": "bad"}], "isError": true})
    );

    let (_, _) = block_on(m.answer(key, &request("tools/call", json!({"name": "fake_tool"}))));
    assert_eq!(fake.calls.lock().unwrap().last().unwrap().1, json!({}));

    for name in ["nope", "broken_tool"] {
        let (status, body) = block_on(m.answer(key, &request("tools/call", json!({"name": name}))));
        assert_eq!(status, 200);
        assert_eq!(
            body.unwrap()["result"],
            json!({"content": [{"type": "text", "text": format!("Unknown tool: {name}")}], "isError": true}),
            "{name}"
        );
    }

    let ping = request("ping", json!({}));
    let second = block_on(m.prepare_launch(asker("S1", &s.cwd), None, None, false));
    assert_eq!(block_on(m.answer(key, &ping)).0, 401);
    assert_eq!(block_on(m.answer(Some(&second.key), &ping)).0, 200);
    drop(ticket);
    assert_eq!(block_on(m.answer(Some(&second.key), &ping)).0, 200);
}

struct FakeSource {
    tools: Mutex<Vec<ToolDef>>,
    answer: Mutex<ToolOutcome>,
    calls: Mutex<Vec<(String, String, Value)>>,
}

fn given_tools() -> Vec<ToolDef> {
    let schema = json!({"type": "object", "properties": {"b": {"enum": [1, null]}}, "x-more": []});
    let plain = ToolDef {
        service: "Jira".to_string(),
        name: "jira_plain".to_string(),
        title: None,
        description: "Plain.".to_string(),
        input_schema: schema,
        annotations: None,
    };
    let full = ToolDef {
        name: "jira_full".to_string(),
        title: Some("Full".to_string()),
        annotations: Some(json!({"readOnlyHint": true})),
        ..plain.clone()
    };
    vec![plain, full]
}

#[async_trait::async_trait]
impl ToolSource for FakeSource {
    async fn tools(&self, asker: &Asker, from: Option<&str>) -> Vec<ToolDef> {
        assert_eq!((asker.session.as_str(), from), ("S1", None));
        self.tools.lock().unwrap().clone()
    }

    async fn call(
        &self,
        asker: &Asker,
        tool: &str,
        args: Value,
        approved: Option<Approved>,
    ) -> Called {
        assert_eq!(approved, None);
        let call = (asker.session.clone(), tool.to_string(), args);
        self.calls.lock().unwrap().push(call);
        Called::Done(self.answer.lock().unwrap().clone())
    }

    async fn decide(&self, _asker: &Asker, _tool: &str) -> Decision {
        unreachable!("nothing here asks")
    }

    fn changed(&self) -> watch::Receiver<u64> {
        watch::channel(0).1
    }
}

fn with_source(s: &Setup, tools: Vec<Arc<dyn AgentTool>>) -> (AgentMcp, Arc<FakeSource>) {
    let source = Arc::new(FakeSource {
        tools: Mutex::new(given_tools()),
        answer: Mutex::new(ToolOutcome::Ok("done".to_string())),
        calls: Mutex::default(),
    });
    let m = mcp(s, tools);
    m.set_source(source.clone());
    (m, source)
}

#[test]
fn the_tools_of_a_source_are_listed_last() {
    let s = setup();
    let mut asks = FakeTool::new("fake_tool");
    asks.auto_allow = false;
    let (m, _) = with_source(&s, vec![Arc::new(asks)]);
    let ticket = block_on(m.prepare_launch(asker("S1", &s.cwd), None, None, false));
    assert_eq!(ticket.tools, ["fake_tool", "jira_plain", "jira_full"]);
    assert_eq!(ticket.auto_allow, ["jira_plain", "jira_full"]);

    let list = request("tools/list", json!({}));
    let (_, body) = block_on(m.answer(Some(&ticket.key), &list));
    let schema = given_tools()[0].input_schema.clone();
    assert_eq!(
        body.unwrap()["result"]["tools"],
        json!([
            {
                "name": "fake_tool",
                "description": "A tool for the tests.",
                "inputSchema": {"type": "object", "properties": {"a": {"type": "number"}}},
            },
            {"name": "jira_plain", "description": "Plain.", "inputSchema": schema},
            {
                "name": "jira_full",
                "title": "Full",
                "description": "Plain.",
                "inputSchema": schema,
                "annotations": {"readOnlyHint": true},
            },
        ])
    );
}

#[test]
fn the_tools_of_a_source_are_called() {
    let s = setup();
    let (m, source) = with_source(&s, vec![Arc::new(FakeTool::new("fake_tool"))]);
    let ticket = block_on(m.prepare_launch(asker("S1", &s.cwd), None, None, false));
    let call = |name: &str| {
        let body = request("tools/call", json!({"name": name, "arguments": {"a": [1]}}));
        let (status, body) = block_on(m.answer(Some(&ticket.key), &body));
        assert_eq!(status, 200);
        body.unwrap()["result"].clone()
    };
    let content =
        json!([{"type": "image", "data": "x"}, {"type": "text", "text": "y", "_meta": {}}]);
    for is_error in [true, false] {
        *source.answer.lock().unwrap() = ToolOutcome::Mcp {
            content: content.as_array().unwrap().clone(),
            is_error,
        };
        let expected = json!({"content": content, "isError": is_error});
        assert_eq!(call("jira_full"), expected);
    }
    *source.answer.lock().unwrap() = ToolOutcome::Err("No.".to_string());
    let error = |text: &str| json!({"content": [{"type": "text", "text": text}], "isError": true});
    assert_eq!(call("jira_plain"), error("No."));

    let made = source.calls.lock().unwrap().len();
    assert_eq!(call("jira_other"), error("Unknown tool: jira_other"));
    call("fake_tool");
    let calls = source.calls.lock().unwrap();
    assert_eq!(calls.len(), made);
    let first = ("S1".to_string(), "jira_full".to_string(), json!({"a": [1]}));
    assert_eq!(calls[0], first);
}

#[test]
fn the_tools_of_a_source_need_no_other() {
    let s = setup();
    let (m, _) = with_source(&s, Vec::new());
    let ticket = block_on(m.prepare_launch(asker("S1", &s.cwd), None, None, false));
    assert_eq!(ticket.tools, ["jira_plain", "jira_full"]);
    assert_eq!(ticket.guide_text, format!("{GUIDE_HEADER}\n"));
    assert!(ticket.guide_file.is_file());
    drop(ticket);

    std::fs::remove_dir_all(s.data.join(GUIDES_DIR)).unwrap();
    std::fs::write(s.data.join(GUIDES_DIR), "in the way").unwrap();
    let ticket = block_on(m.prepare_launch(asker("S1", &s.cwd), None, None, false));
    assert!(ticket.tools.is_empty() && ticket.auto_allow.is_empty());
}

#[test]
fn a_tool_that_is_not_given_is_as_if_it_was_not_there() {
    for opened_by_schedule in [false, true] {
        let s = setup();
        let report = Arc::new(FakeTool {
            only_of_schedules: true,
            ..FakeTool::new("report")
        });
        let tools: Vec<Arc<dyn AgentTool>> = vec![Arc::new(FakeTool::new("a")), report.clone()];
        let m = mcp(&s, tools);
        let launched = m.prepare_launch(asker("S1", &s.cwd), None, None, opened_by_schedule);
        let ticket = block_on(launched);
        let expected = match opened_by_schedule {
            true => vec!["a", "report"],
            false => vec!["a"],
        };
        assert_eq!(ticket.tools, expected);
        assert_eq!(ticket.auto_allow, expected);
        let guide = ticket.guide_text.contains("## report");
        assert_eq!(guide, opened_by_schedule);
        let ask = |method: &str, params: Value| {
            let body = request(method, params);
            let answer = block_on(m.answer(Some(&ticket.key), &body));
            answer.1.unwrap()["result"].take()
        };
        let listed = ask("tools/list", json!({}));
        assert_eq!(listed["tools"].as_array().unwrap().len(), expected.len());
        let called = ask("tools/call", json!({"name": "report"}));
        let told = match opened_by_schedule {
            true => "done",
            false => "Unknown tool: report",
        };
        assert_eq!(called["content"][0]["text"], told);
        let calls = report.calls.lock().unwrap().len();
        assert_eq!(calls, usize::from(opened_by_schedule));
    }
}

#[test]
fn a_session_keeps_the_tools_of_its_start() {
    let s = setup();
    let (m, source) = with_source(&s, Vec::new());
    let start = || block_on(m.prepare_launch(asker("S1", &s.cwd), None, None, false));
    let ask = |ticket: &LaunchTicket, method: &str, params: Value| {
        let body = request(method, params);
        let answer = m.answer(Some(&ticket.key), &body);
        block_on(answer).1.unwrap()["result"].take()
    };
    let listed = |ticket: &LaunchTicket| {
        let list = ask(ticket, "tools/list", json!({}));
        let tools = list["tools"].as_array().unwrap().iter();
        let names = tools.map(|tool| tool["name"].as_str().unwrap().to_string());
        names.collect::<Vec<_>>()
    };
    let call = |ticket: &LaunchTicket| {
        let result = ask(ticket, "tools/call", json!({"name": "jira_full"}));
        result["content"][0]["text"].as_str().unwrap().to_string()
    };

    source.tools.lock().unwrap().pop();
    let first = start();
    *source.tools.lock().unwrap() = given_tools();
    assert_eq!(listed(&first), ["jira_plain"]);
    assert_eq!(call(&first), "Unknown tool: jira_full");
    assert!(source.calls.lock().unwrap().is_empty());

    let again = start();
    assert_eq!(listed(&again), ["jira_plain", "jira_full"]);
    assert_eq!(call(&again), "done");
    let calls = source.calls.lock().unwrap();
    assert_eq!((calls.len(), calls[0].0.as_str()), (1, "S1"));
}

#[tokio::test]
async fn a_picture_is_shown_while_the_owner_of_the_session_is_away() {
    let s = setup();
    let db = hub_base::Db::new(crate::store::open(&s.data).unwrap());
    let clock = Arc::new(hub_base::clock::ManualClock::new(1_800_000_000));
    let pictures = crate::pictures::RenderHtml::new(db, clock, false);
    let (m, owner) = with_source(&s, vec![Arc::new(pictures)]);
    let away = ToolOutcome::Err("The owner is not connected.".to_string());
    *owner.answer.lock().unwrap() = away.clone();
    let ticket = m
        .prepare_launch(asker("S1", &s.cwd), None, None, false)
        .await;
    let launch = m.launch_of(&ticket.key).unwrap();

    assert_eq!(m.call(&launch, "jira_plain", json!({})).await, away);
    assert_eq!(owner.calls.lock().unwrap().len(), 1);
    let file = s.data.join("drafts").join("S1").join("a.html");
    std::fs::write(&file, "<h1>Hi</h1>").unwrap();
    let shown = m
        .call(&launch, "render_html", json!({ "path": file }))
        .await;
    assert!(matches!(shown, ToolOutcome::Ok(_)), "{shown:?}");
    assert_eq!(owner.calls.lock().unwrap().len(), 1);
}
