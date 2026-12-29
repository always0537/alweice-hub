use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::json;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use super::*;
use crate::agent_mcp::{AgentMcp, lock};
use crate::sessions::live_tests::{
    allow, asked, closed, live, pending, ready_now, subscribe, until_kind,
};
use crate::sessions::tests::Fixture;
use crate::sessions::{SessionError, Subscription};

const OFF: &str = "The user turned this tool off in Alweice Hub.";

/// Decides as it is set, and notes what it was asked.
struct FakeSource {
    decision: Mutex<Decision>,
    calls: Mutex<Vec<(String, Value, Option<Approved>)>>,
    decides: Mutex<usize>,
    /// The calls, and the decisions, that are not answered at once.
    held_calls: Mutex<VecDeque<Gate>>,
    held_decides: Mutex<VecDeque<Gate>>,
    changes: watch::Sender<u64>,
}

struct Gate {
    reached: oneshot::Sender<()>,
    release: oneshot::Receiver<()>,
}

/// The test's end of a [`Gate`]; dropping it lets go too.
struct Held {
    reached: Option<oneshot::Receiver<()>>,
    _release: oneshot::Sender<()>,
}

impl Held {
    async fn reached(&mut self) {
        self.reached.take().unwrap().await.unwrap();
    }
}

fn hold(gates: &Mutex<VecDeque<Gate>>) -> Held {
    let (reached, there) = oneshot::channel();
    let (release, released) = oneshot::channel();
    gates.lock().unwrap().push_back(Gate {
        reached,
        release: released,
    });
    Held {
        reached: Some(there),
        _release: release,
    }
}

async fn pass(gates: &Mutex<VecDeque<Gate>>) {
    let gate = gates.lock().unwrap().pop_front();
    if let Some(gate) = gate {
        let _ = gate.reached.send(());
        let _ = gate.release.await;
    }
}

impl FakeSource {
    /// What it decides from now on.
    fn set(&self, decision: Decision) {
        *self.decision.lock().unwrap() = decision;
        self.changes.send_modify(|changes| *changes += 1);
    }

    /// What each call was approved by.
    fn approvals(&self) -> Vec<Option<Approved>> {
        let calls = self.calls.lock().unwrap();
        calls.iter().map(|call| call.2).collect()
    }

    fn decides(&self) -> usize {
        *self.decides.lock().unwrap()
    }
}

#[async_trait::async_trait]
impl ToolSource for FakeSource {
    fn tools(&self, _: &str, _: Option<&str>) -> Vec<ToolDef> {
        let edit = ToolDef {
            service: "Jira".to_string(),
            name: "jira_edit".to_string(),
            title: Some("Edit issue".to_string()),
            description: String::new(),
            input_schema: json!({"type": "object"}),
            annotations: None,
        };
        let add = ToolDef {
            name: "jira_add".to_string(),
            title: None,
            ..edit.clone()
        };
        vec![edit, add]
    }

    async fn call(&self, _: &str, tool: &str, args: Value, approved: Option<Approved>) -> Called {
        let call = (tool.to_string(), args, approved);
        self.calls.lock().unwrap().push(call);
        let decision = self.decision.lock().unwrap().clone();
        pass(&self.held_calls).await;
        match decision {
            Decision::Refused(why) => Called::Done(ToolOutcome::Err(why)),
            Decision::Ask | Decision::Unreachable if approved.is_none() => Called::Ask,
            _ => Called::Done(done()),
        }
    }

    async fn decide(&self, _: &str, _: &str) -> Decision {
        *self.decides.lock().unwrap() += 1;
        let decision = self.decision.lock().unwrap().clone();
        pass(&self.held_decides).await;
        decision
    }

    fn changed(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }
}

fn done() -> ToolOutcome {
    ToolOutcome::Ok("done".to_string())
}

fn told(text: &str) -> ToolOutcome {
    ToolOutcome::Err(text.to_string())
}

fn off() -> Decision {
    Decision::Refused(OFF.to_string())
}

/// A session in a turn that goes on, whose agent has the tools of a source that asks.
struct Rig {
    _fx: Fixture,
    source: Arc<FakeSource>,
    mcp: Arc<AgentMcp>,
    sessions: Arc<Sessions>,
    sub: Subscription,
    id: String,
}

impl Rig {
    async fn new() -> Rig {
        let fx = Fixture::new();
        fx.write_script(live(json!({}), json!({"prompts": [{"steps": []}]})));
        let source = Arc::new(FakeSource {
            decision: Mutex::new(Decision::Ask),
            calls: Mutex::default(),
            decides: Mutex::default(),
            held_calls: Mutex::default(),
            held_decides: Mutex::default(),
            changes: watch::Sender::new(0),
        });
        let log = hub_base::log::Log::new(&fx.data);
        let mcp = AgentMcp::new(fx.data.clone(), 7801, "0".to_string(), log, Vec::new());
        let mcp = Arc::new(mcp);
        mcp.set_source(source.clone());
        let sessions = Arc::new(fx.open().with_agent_mcp(mcp.clone()));
        mcp.set_sessions(&sessions);
        let mut sub = subscribe(&sessions).await;
        let id = fx.create(&sessions, "go").await;
        until_kind(&mut sub, "session.turn_started").await;
        Rig {
            _fx: fx,
            source,
            mcp,
            sessions,
            sub,
            id,
        }
    }

    fn call(&self, args: Value) -> JoinHandle<ToolOutcome> {
        self.call_tool("jira_edit", args)
    }

    fn call_tool(&self, tool: &'static str, args: Value) -> JoinHandle<ToolOutcome> {
        let launch = lock(&self.mcp.registry)[&self.id].clone();
        let mcp = self.mcp.clone();
        tokio::spawn(async move { mcp.call(&launch, tool, args).await })
    }

    async fn asked(&mut self) -> String {
        asked(&mut self.sub).await
    }

    async fn closed(&mut self, request: &str) -> Value {
        closed(&mut self.sub, request).await
    }

    async fn answer(&self, request: &str, option: &str) {
        self.try_answer(request, option).await.unwrap();
    }

    async fn try_answer(&self, request: &str, option: &str) -> Result<(), SessionError> {
        let answer = allow(option);
        self.sessions.answer(&self.id, request, answer).await
    }

    async fn pending(&self) -> Vec<String> {
        pending(&self.sessions, &self.id).await
    }

    /// The questions since the last look.
    async fn new_questions(&mut self) -> usize {
        // Whatever was sent to the session before this is done.
        self.pending().await;
        let events = ready_now(&mut self.sub).await;
        let requests = events.iter().filter(|e| e["type"] == "session.request");
        requests.count()
    }
}

/// Waits until `check` holds, without moving the clock.
async fn eventually(what: &str, check: impl Fn() -> bool) {
    let start = Instant::now();
    while !check() {
        assert!(start.elapsed() < Duration::from_secs(20), "never: {what}");
        tokio::task::yield_now().await;
    }
}

#[tokio::test(start_paused = true)]
async fn ask_then_do() {
    let mut rig = Rig::new().await;
    rig.source.set(Decision::Go);
    assert_eq!(rig.call(json!({})).await.unwrap(), done());
    assert_eq!(rig.new_questions().await, 0);
    rig.source.set(Decision::Ask);

    for (option, approved) in [
        ("allow", Some(Approved::Once)),
        ("allow_session", Some(Approved::Session)),
        ("deny", None),
    ] {
        rig.source.calls.lock().unwrap().clear();
        let args = json!({"key": "A-1", "n": [1, null]});
        let call = rig.call(args.clone());
        let request = rig.asked().await;
        let view = rig.sessions.items(&rig.id).await.unwrap();
        assert_eq!(view.pending[0].title, "Jira: Edit issue");
        rig.answer(&request, option).await;
        let expected = match approved {
            Some(_) => done(),
            None => told("The user said no."),
        };
        assert_eq!(call.await.unwrap(), expected);
        let mut calls = vec![("jira_edit".to_string(), args.clone(), None)];
        calls.extend(approved.map(|by| ("jira_edit".to_string(), args, Some(by))));
        assert_eq!(*rig.source.calls.lock().unwrap(), calls);
    }

    // A tool without a title is shown by its name.
    let _call = rig.call_tool("jira_add", json!({}));
    rig.asked().await;
    let view = rig.sessions.items(&rig.id).await.unwrap();
    assert_eq!(view.pending[0].title, "Jira: jira_add");
}

#[tokio::test(start_paused = true)]
async fn withdrawn() {
    let mut rig = Rig::new().await;
    let call = rig.call(json!({}));
    rig.asked().await;
    rig.sessions.interrupt(&rig.id).await.unwrap();
    let outcome = call.await.unwrap();
    assert_eq!(outcome, told("The question was withdrawn."));
    assert_eq!(rig.source.approvals(), [None]);
}

#[tokio::test(start_paused = true)]
async fn a_change_while_waiting() {
    for (decision, outcome) in [(off(), told(OFF)), (Decision::Go, done())] {
        let mut rig = Rig::new().await;
        let call = rig.call(json!({}));
        let request = rig.asked().await;
        rig.source.set(decision);
        assert_eq!(rig.closed(&request).await, json!(["cancelled", null]));
        assert_eq!(call.await.unwrap(), outcome);
        assert_eq!(rig.source.approvals(), [None, None]);
        assert_eq!(rig.new_questions().await, 0);
    }
    for decision in [Decision::Ask, Decision::Unreachable] {
        let mut rig = Rig::new().await;
        let call = rig.call(json!({}));
        let request = rig.asked().await;
        for times in 1..3 {
            rig.source.set(decision.clone());
            eventually("a decision", || rig.source.decides() == times).await;
        }
        assert_eq!(rig.pending().await, [request.as_str()]);
        assert_eq!(rig.new_questions().await, 0);
        rig.answer(&request, "allow").await;
        assert_eq!(call.await.unwrap(), done());
        assert_eq!(rig.source.approvals(), [None, Some(Approved::Once)]);
    }
}

#[tokio::test(start_paused = true)]
async fn a_change_before_the_question() {
    let mut rig = Rig::new().await;
    let mut held = hold(&rig.source.held_calls);
    let call = rig.call(json!({}));
    held.reached().await;
    rig.source.set(off());
    drop(held);
    assert_eq!(call.await.unwrap(), told(OFF));
    assert_eq!(rig.source.approvals(), [None, None]);
    rig.new_questions().await;
    assert!(rig.pending().await.is_empty());
}

#[tokio::test(start_paused = true)]
async fn an_answer_while_deciding() {
    let mut rig = Rig::new().await;
    let call = rig.call(json!({}));
    let request = rig.asked().await;
    let mut held = hold(&rig.source.held_decides);
    rig.source.set(Decision::Ask);
    held.reached().await;
    rig.answer(&request, "allow").await;
    assert_eq!(call.await.unwrap(), done());
    assert_eq!(rig.source.approvals(), [None, Some(Approved::Once)]);
}

#[tokio::test(start_paused = true)]
async fn waits_as_long_as_it_takes() {
    let mut rig = Rig::new().await;
    let call = rig.call(json!({}));
    let request = rig.asked().await;
    tokio::time::sleep(Duration::from_secs(6 * 24 * 60 * 60)).await;
    assert_eq!(rig.pending().await, [request.as_str()]);
    assert!(!call.is_finished());
    rig.answer(&request, "allow").await;
    assert_eq!(call.await.unwrap(), done());
    assert_eq!(rig.source.approvals(), [None, Some(Approved::Once)]);
}
