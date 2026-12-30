use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use hub_agent_base::quota::ExtraUsage;
use hub_base::tool::Approved;
use serde_json::json;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use super::*;
use crate::agent_mcp::{AgentMcp, lock};
use crate::quotas::QuotaSettings;
use crate::sessions::live_tests::{
    AS, allow, asked, closed, delay, live, pending, prompts_added, prompts_sent, ready_now,
    subscribe, turn_done, until_ended, until_kind,
};
use crate::sessions::tests::{Fixture, START};
use crate::sessions::{Caller, SessionError, Subscription};

const OFF: &str = "The user turned this tool off in Alweice Hub.";

/// Decides as it is set, and notes what it was asked.
struct FakeSource {
    decision: Mutex<Decision>,
    calls: Mutex<Vec<(String, Value, Option<Approved>)>>,
    decides: Mutex<usize>,
    /// What the next calls are answered with instead.
    answers: Mutex<VecDeque<Called>>,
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
    async fn tools(&self, _: &Asker, _: Option<&str>) -> Vec<ToolDef> {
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

    async fn call(&self, _: &Asker, tool: &str, args: Value, approved: Option<Approved>) -> Called {
        let call = (tool.to_string(), args, approved);
        self.calls.lock().unwrap().push(call);
        let decision = self.decision.lock().unwrap().clone();
        let answer = self.answers.lock().unwrap().pop_front();
        pass(&self.held_calls).await;
        if let Some(answer) = answer {
            return answer;
        }
        match decision {
            Decision::Refused(why) => Called::Done(ToolOutcome::Err(why)),
            Decision::Ask | Decision::Unreachable if approved.is_none() => Called::Ask,
            _ => Called::Done(done()),
        }
    }

    async fn decide(&self, _: &Asker, _: &str) -> Decision {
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

fn not_yet() -> ToolOutcome {
    let text = "The user has not answered yet, and was not told no. The question stays open. Do \
                not call this tool again now: end your turn or do other work. You will get a \
                message once the user has answered.";
    ToolOutcome::Ok(text.to_string())
}

const ALLOWED: &str = "[Alweice Hub] The user answered: allowed. If you have not called jira_edit \
                       again since you asked, call it now with exactly the same arguments.";
const NO: &str = "[Alweice Hub] The user answered: no. Do not call jira_edit for this.";
const TURNED_OFF: &str = "[Alweice Hub] The user turned this tool off in Alweice Hub. Do not call \
                          jira_edit for this.";
const ONCE: Option<Approved> = Some(Approved::Once);

fn off() -> Decision {
    Decision::Refused(OFF.to_string())
}

/// A session in a turn that goes on, whose agent has the tools of a source that asks.
struct Rig {
    fx: Fixture,
    source: Arc<FakeSource>,
    mcp: Arc<AgentMcp>,
    sessions: Arc<Sessions>,
    sub: Subscription,
    id: String,
}

impl Rig {
    async fn new() -> Rig {
        Rig::start(None, "go").await
    }

    /// Its agent waits for 170 seconds: 95 for the user.
    async fn hurried() -> Rig {
        Rig::start(Some(Duration::from_secs(170)), "go").await
    }

    /// `text` starts the turn: one with `short` in it ends after 200 seconds.
    async fn start(tool_wait: Option<Duration>, text: &str) -> Rig {
        let fx = Fixture::new();
        let short = json!([delay(200_000), turn_done()]);
        let rules = json!([{"match": "short", "steps": short}, {"steps": []}]);
        let mut script = live(json!({}), json!({ "prompts": rules }));
        script["history"] = json!({ AS: {"items": []} });
        fx.write_script(script);
        let source = Arc::new(FakeSource {
            decision: Mutex::new(Decision::Ask),
            calls: Mutex::default(),
            decides: Mutex::default(),
            answers: Mutex::default(),
            held_calls: Mutex::default(),
            held_decides: Mutex::default(),
            changes: watch::Sender::new(0),
        });
        let log = hub_base::log::Log::new(&fx.data);
        let mcp = AgentMcp::new(fx.data.clone(), 7801, "0".to_string(), log, Vec::new());
        let mcp = Arc::new(mcp);
        mcp.set_source(source.clone());
        let sessions = fx.open().with_agent_mcp(mcp.clone());
        let sessions = Arc::new(sessions.with_tool_wait(tool_wait));
        mcp.set_sessions(&sessions);
        let mut sub = subscribe(&sessions).await;
        let id = fx.create(&sessions, text).await;
        until_kind(&mut sub, "session.turn_started").await;
        Rig {
            fx,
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

    /// A question of a call with `args` the agent did not wait for.
    async fn kept(&mut self, args: Value) -> String {
        let call = self.call(args);
        let request = self.asked().await;
        assert_eq!(call.await.unwrap(), not_yet());
        assert_eq!(self.pending().await, [request.as_str()]);
        request
    }

    /// The messages the Hub gave the agent.
    fn messages(&self) -> Vec<String> {
        let added = prompts_added(&self.fx).into_iter().map(|(_, text)| text);
        let all = prompts_sent(&self.fx).into_iter().chain(added);
        all.filter(|text| text.starts_with("[Alweice Hub]"))
            .collect()
    }

    /// Waits for the first message of the Hub.
    async fn message(&self) -> String {
        eventually("a message", || !self.messages().is_empty()).await;
        self.messages().remove(0)
    }

    /// No message of the Hub went before one the user sends now.
    async fn no_message(&self) {
        self.sessions
            .prompt(&self.id, "by the way", &[])
            .await
            .unwrap();
        assert!(self.messages().is_empty());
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

async fn seconds(secs: u64) {
    tokio::time::sleep(Duration::from_secs(secs)).await;
}

#[tokio::test(start_paused = true)]
async fn the_agent_is_told_to_go_on() {
    let mut rig = Rig::hurried().await;
    let start = tokio::time::Instant::now();
    let call = rig.call(json!({}));
    let request = rig.asked().await;
    seconds(94).await;
    assert!(!call.is_finished());
    assert_eq!(call.await.unwrap(), not_yet());
    assert_eq!(start.elapsed().as_secs(), 95);
    assert_eq!(rig.pending().await, [request.as_str()]);
    assert_eq!(rig.source.approvals(), [None]);
    rig.no_message().await;
}

#[tokio::test(start_paused = true)]
async fn answered_right_at_the_limit() {
    for at in [94_999, 95_000, 95_001] {
        let mut rig = Rig::hurried().await;
        let call = rig.call(json!({}));
        let request = rig.asked().await;
        tokio::time::sleep(Duration::from_millis(at)).await;
        rig.answer(&request, "allow").await;
        let outcome = call.await.unwrap();
        if at != 95_000 {
            assert_eq!(outcome == done(), at < 95_000);
        }
        if outcome == done() {
            rig.no_message().await;
        } else {
            assert_eq!(outcome, not_yet());
            assert_eq!(rig.message().await, ALLOWED);
            assert_eq!(rig.call(json!({})).await.unwrap(), done());
        }
        assert_eq!(rig.source.approvals(), [None, ONCE], "{at}");
    }

    // The answer comes first, and the call wants the question kept before it knows.
    let mut rig = Rig::hurried().await;
    let question = ToolQuestion {
        call: CallId::new(),
        tool: "jira_edit".to_string(),
        title: "Jira: Edit".to_string(),
        args: json!({}),
    };
    let (sessions, id, call) = (rig.sessions.clone(), rig.id.clone(), question.call);
    let mut asking = pin!(sessions.ask_user(&id, question));
    tokio::select! {
        biased;
        _ = &mut asking => panic!("nobody answered"),
        request = rig.asked() => rig.answer(&request, "allow_session").await,
    }
    assert!(sessions.keep_question(&id, call).await.is_none());
    assert_eq!(asking.await, Answered::Session);
}

#[tokio::test(start_paused = true)]
async fn a_change_right_at_the_limit() {
    let mut rig = Rig::hurried().await;
    let call = rig.call(json!({}));
    let request = rig.asked().await;
    seconds(94).await;
    let mut late = hold(&rig.source.held_decides);
    let mut again = hold(&rig.source.held_decides);
    rig.source.set(off());
    late.reached().await;
    assert_eq!(call.await.unwrap(), not_yet());
    again.reached().await;
    assert_eq!(rig.pending().await, [request.as_str()]);
    drop(again);
    assert_eq!(rig.closed(&request).await, json!(["cancelled", null]));
    assert_eq!(rig.message().await, TURNED_OFF);
    assert_eq!(rig.source.approvals(), [None]);
}

#[tokio::test(start_paused = true)]
async fn answered_later() {
    for (option, approved) in [
        ("allow", Approved::Once),
        ("allow_session", Approved::Session),
    ] {
        let mut rig = Rig::hurried().await;
        let args = json!({"key": "A-1"});
        let request = rig.kept(args.clone()).await;
        seconds(3600).await;
        rig.answer(&request, option).await;
        assert!(rig.pending().await.is_empty());
        assert_eq!(rig.message().await, ALLOWED);
        assert_eq!(rig.call(args.clone()).await.unwrap(), done());
        assert_eq!(rig.new_questions().await, 0);
        assert_eq!(rig.source.approvals(), [None, Some(approved)]);
        let _again = rig.call(args);
        assert_ne!(rig.asked().await, request);
        assert_eq!(rig.messages().len(), 1);
    }
}

#[tokio::test(start_paused = true)]
async fn said_no_later() {
    let mut rig = Rig::hurried().await;
    let request = rig.kept(json!({})).await;
    rig.answer(&request, "deny").await;
    assert_eq!(rig.message().await, NO);
    assert_eq!(rig.source.approvals(), [None]);
    // The no was for that call.
    let _again = rig.call(json!({}));
    rig.asked().await;

    let mut rig = Rig::hurried().await;
    let request = rig.kept(json!({})).await;
    let reply = rig.sessions.reply(&rig.id, &request, "Not that one");
    reply.await.unwrap();
    assert_eq!(rig.message().await, NO);
    assert_eq!(prompts_added(&rig.fx)[0].1, "Not that one");

    for (decision, message) in [(off(), TURNED_OFF), (Decision::Go, ALLOWED)] {
        let mut rig = Rig::hurried().await;
        let request = rig.kept(json!({})).await;
        rig.source.set(decision);
        assert_eq!(rig.closed(&request).await, json!(["cancelled", null]));
        assert_eq!(rig.message().await, message);
        assert_eq!(rig.source.approvals(), [None]);
        // Nothing is left of it for a later call.
        rig.source.set(Decision::Ask);
        let _again = rig.call(json!({}));
        rig.asked().await;
    }
}

#[tokio::test(start_paused = true)]
async fn one_permission_one_call() {
    let args = |text: &str| -> Value { serde_json::from_str(text).unwrap() };
    let first = args(r#"{"key": "A-1", "to": {"a": 1, "b": [2]}}"#);
    let mut rig = Rig::hurried().await;
    let request = rig.kept(first.clone()).await;
    rig.answer(&request, "allow").await;
    let _other = rig.call(args(r#"{"key": "A-2", "to": {"a": 1, "b": [2]}}"#));
    rig.asked().await;
    let _other = rig.call_tool("jira_add", first.clone());
    rig.asked().await;
    let turned = rig.call(args(r#"{"to": {"b": [2], "a": 1}, "key": "A-1"}"#));
    assert_eq!(turned.await.unwrap(), done());

    let mut rig = Rig::hurried().await;
    let request = rig.kept(first.clone()).await;
    rig.answer(&request, "allow").await;
    let calls = [rig.call(first.clone()), rig.call(first)];
    rig.asked().await;
    let is_done = |call: &&JoinHandle<ToolOutcome>| call.is_finished();
    eventually("a call", || calls.iter().any(|call| call.is_finished())).await;
    assert_eq!(calls.iter().filter(is_done).count(), 1);
    assert_eq!(rig.new_questions().await, 0);
    let approvals = rig.source.approvals();
    assert_eq!(approvals.iter().filter(|by| by.is_some()).count(), 1);
}

#[tokio::test(start_paused = true)]
async fn asked_again_before_the_answer() {
    let mut rig = Rig::hurried().await;
    let request = rig.kept(json!({})).await;
    let call = rig.call(json!({}));
    eventually("the call", || rig.source.approvals().len() == 2).await;
    seconds(60).await;
    assert_eq!(rig.pending().await, [request.as_str()]);
    assert_eq!(rig.new_questions().await, 0);
    rig.answer(&request, "allow").await;
    assert_eq!(call.await.unwrap(), done());
    rig.no_message().await;
    assert_eq!(rig.source.approvals(), [None, None, ONCE]);

    // Kept once more when nobody answers that call either.
    let request = rig.kept(json!({"n": 2})).await;
    assert_eq!(rig.call(json!({"n": 2})).await.unwrap(), not_yet());
    assert_eq!(rig.pending().await, [request.as_str()]);
    rig.answer(&request, "deny").await;
    assert_eq!(rig.message().await, NO);
}

#[tokio::test(start_paused = true)]
async fn asked_again_after_the_answer() {
    let mut rig = Rig::hurried().await;
    let request = rig.kept(json!({})).await;
    rig.answer(&request, "allow").await;
    assert_eq!(rig.call(json!({})).await.unwrap(), done());
    // It reads this only now.
    assert_eq!(rig.message().await, ALLOWED);
    assert!(ALLOWED.contains("If you have not called jira_edit again since you asked"));
    assert_eq!(rig.source.approvals(), [None, ONCE]);
}

#[tokio::test(start_paused = true)]
async fn how_long_a_kept_question_stays() {
    let mut rig = Rig::start(Some(Duration::from_secs(170)), "short").await;
    let request = rig.kept(json!({})).await;
    until_kind(&mut rig.sub, "session.turn_ended").await;
    assert_eq!(rig.pending().await, [request.as_str()]);
    let next = rig.sessions.prompt(&rig.id, "go on", &[]);
    next.await.unwrap();
    rig.sessions.interrupt(&rig.id).await.unwrap();
    let cancelled = json!(["cancelled", null]);
    assert_eq!(rig.closed(&request).await, cancelled);

    let allowed = rig.kept(json!({"n": 1})).await;
    rig.answer(&allowed, "allow").await;
    let request = rig.kept(json!({"n": 2})).await;
    rig.sessions.end(&rig.id).await.unwrap();
    assert_eq!(rig.closed(&request).await, cancelled);
    until_ended(&mut rig.sub, &rig.id).await;
    rig.sessions.resume(&rig.id, None).await.unwrap();
    let _again = rig.call(json!({"n": 1}));
    rig.asked().await;
}

/// The agent's work is held back: it would cost extra.
async fn hold_back(rig: &Rig) -> watch::Sender<usize> {
    let browsers = watch::Sender::new(0);
    rig.sessions.start_quotas(QuotaSettings {
        probe_dir: rig.fx.data.join("quota-probe"),
        reader_override: None,
        idle: Duration::from_secs(1_000_000),
        browsers: browsers.subscribe(),
        #[cfg(feature = "test-hooks")]
        read_starts: None,
    });
    let agent = rig.fx.ok.id.as_str();
    let extra = ExtraUsage {
        available: true,
        spending_until: Some(START + 1_000_000),
    };
    let quotas = rig.sessions.quotas();
    quotas.observe(agent, Vec::new(), Some(extra), tokio::time::Instant::now());
    eventually("the pause", || quotas.paused(agent).is_some()).await;
    browsers
}

#[tokio::test(start_paused = true)]
async fn the_message_could_not_be_given() {
    let mut rig = Rig::start(Some(Duration::from_secs(170)), "short").await;
    let request = rig.kept(json!({})).await;
    until_kind(&mut rig.sub, "session.turn_ended").await;
    let _browsers = hold_back(&rig).await;
    rig.answer(&request, "allow").await;
    assert!(rig.pending().await.is_empty());
    eventually("the log", || {
        let log = rig.fx.log_text();
        log.contains("the answer to a question about a tool was not given to the agent")
    })
    .await;
    assert!(rig.messages().is_empty());
    assert_eq!(rig.call(json!({})).await.unwrap(), done());
    assert_eq!(rig.source.approvals(), [None, ONCE]);
}

#[tokio::test(start_paused = true)]
async fn taken_over_meanwhile() {
    let mut rig = Rig::new().await;
    let call = rig.call(json!({}));
    let request = rig.asked().await;
    let elsewhere = || Caller::Elsewhere {
        launch: None,
        tools: None,
    };
    let taken = rig.sessions.take_over(&rig.id, elsewhere());
    taken.await.unwrap();
    eventually("a decision", || rig.source.decides() == 1).await;
    assert_eq!(rig.pending().await, [request.as_str()]);
    // The next owner decides otherwise, and nothing else changes.
    *rig.source.decision.lock().unwrap() = off();
    let taken = rig.sessions.take_over(&rig.id, elsewhere());
    taken.await.unwrap();
    assert_eq!(call.await.unwrap(), told(OFF));

    let mut rig = Rig::hurried().await;
    let request = rig.kept(json!({})).await;
    rig.answer(&request, "allow").await;
    let taken = rig.sessions.take_over(&rig.id, elsewhere());
    taken.await.unwrap();
    let _again = rig.call(json!({}));
    rig.asked().await;

    // A kept question is decided again too.
    let mut rig = Rig::hurried().await;
    let request = rig.kept(json!({})).await;
    *rig.source.decision.lock().unwrap() = off();
    let taken = rig.sessions.take_over(&rig.id, elsewhere());
    taken.await.unwrap();
    rig.closed(&request).await;
    assert_eq!(rig.message().await, TURNED_OFF);
}

#[tokio::test(start_paused = true)]
async fn taken_up_by_a_new_call() {
    let mut rig = Rig::hurried().await;
    let request = rig.kept(json!({})).await;
    let call = rig.call(json!({}));
    eventually("the call", || rig.source.approvals().len() == 2).await;
    assert_eq!(rig.pending().await, [request.as_str()]);
    rig.source.set(Decision::Go);
    assert_eq!(call.await.unwrap(), done());
    assert_eq!(rig.closed(&request).await, json!(["cancelled", null]));
    assert_eq!(rig.source.approvals(), [None, None, None]);
    assert_eq!(rig.source.decides(), 1);
    rig.no_message().await;
}

#[tokio::test(start_paused = true)]
async fn the_limit_is_only_for_the_user() {
    let mut rig = Rig::hurried().await;
    let call = rig.call(json!({}));
    let request = rig.asked().await;
    seconds(94).await;
    let mut held = hold(&rig.source.held_calls);
    rig.source.set(Decision::Go);
    held.reached().await;
    assert_eq!(rig.closed(&request).await, json!(["cancelled", null]));
    seconds(60).await;
    assert!(!call.is_finished());
    drop(held);
    assert_eq!(call.await.unwrap(), done());
    assert_eq!(rig.source.approvals(), [None, None]);
}

#[tokio::test(start_paused = true)]
async fn asked_again_with_no_time_left() {
    let mut rig = Rig::hurried().await;
    let call = rig.call(json!({}));
    let first = rig.asked().await;
    seconds(94).await;
    let mut held = hold(&rig.source.held_calls);
    rig.source.answers.lock().unwrap().push_back(Called::Ask);
    rig.source.set(Decision::Go);
    held.reached().await;
    *rig.source.decision.lock().unwrap() = Decision::Ask;
    seconds(10).await;
    let now = tokio::time::Instant::now();
    drop(held);
    assert_eq!(call.await.unwrap(), not_yet());
    assert!(now.elapsed() < Duration::from_secs(1));
    let second = rig.asked().await;
    assert_ne!(first, second);
    assert_eq!(rig.pending().await, [second.as_str()]);
    rig.answer(&second, "allow").await;
    assert_eq!(rig.message().await, ALLOWED);
    assert_eq!(rig.call(json!({})).await.unwrap(), done());
    assert_eq!(rig.source.approvals(), [None, None, ONCE]);
}

#[tokio::test(start_paused = true)]
async fn answered_while_calling_again() {
    let no = told("The user said no.");
    for (option, outcome, approvals) in [
        ("allow", done(), vec![None, None, ONCE]),
        ("deny", no, vec![None, None]),
    ] {
        let mut rig = Rig::hurried().await;
        let request = rig.kept(json!({})).await;
        let mut held = hold(&rig.source.held_calls);
        let call = rig.call(json!({}));
        held.reached().await;
        rig.answer(&request, option).await;
        drop(held);
        assert_eq!(call.await.unwrap(), outcome);
        assert_eq!(rig.new_questions().await, 0);
        assert_eq!(rig.source.approvals(), approvals);
        let _again = rig.call(json!({}));
        rig.asked().await;
    }

    // A no that the call did not need is not kept for another.
    let mut rig = Rig::hurried().await;
    let request = rig.kept(json!({})).await;
    let mut held = hold(&rig.source.held_calls);
    let answer = Called::Done(done());
    rig.source.answers.lock().unwrap().push_back(answer);
    let call = rig.call(json!({}));
    held.reached().await;
    rig.answer(&request, "deny").await;
    drop(held);
    assert_eq!(call.await.unwrap(), done());
    let _again = rig.call(json!({}));
    rig.asked().await;
}
