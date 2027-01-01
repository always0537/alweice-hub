use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;

use hub_agent_base::session::script::ScriptCall;
use hub_agent_base::session::{
    AgentCtx, DriverError, ExistingSession, HubCommand, Item, LiveSession, PluginSwitches, Reply,
    SessionDriver, SessionEvent, StartSpec, Transcript,
};
use serde_json::{Value, json};
use tokio::task::JoinHandle;

use super::{Caller, WhilePaused};
use crate::LaunchPlugins;
use crate::sessions::tests::{Fixture, S1, S2, S3, START};
use crate::sessions::{
    Answered, Attention, CallId, NoticeKind, SessionError, SessionState, Sessions, Subscription,
    ToolQuestion,
};

pub(crate) const AS: &str = "aaaaaaaa-0000-0000-0000-000000000001";

const WAIT: Duration = Duration::from_secs(600);

pub(crate) fn models() -> Value {
    json!([{"id": "default", "name": "Default"}, {"id": "fast", "name": "Fast"}])
}

pub(crate) fn modes() -> Value {
    json!([{"id": "default", "name": "Ask"}, {"id": "auto", "name": "Auto"}])
}

pub(crate) fn efforts() -> Value {
    json!([{"id": "low", "name": "Low"}, {"id": "high", "name": "High"}])
}

pub(crate) fn live(start_extra: Value, rest: Value) -> Value {
    let mut start = json!({
        "agentSessionId": AS,
        "models": models(), "model": "default",
        "modes": modes(), "mode": "default",
        "efforts": efforts(), "effort": "low",
    });
    for (k, v) in start_extra.as_object().unwrap() {
        start[k] = v.clone();
    }
    let mut live = json!({ "start": start });
    for (k, v) in rest.as_object().unwrap() {
        live[k] = v.clone();
    }
    json!({ "live": live })
}

pub(crate) fn on_prompt(steps: Value) -> Value {
    json!({ "prompts": [{ "steps": steps }] })
}

pub(crate) fn ev(kind: &str, data: Value) -> Value {
    json!({ "type": kind, "data": data })
}

pub(crate) fn delay(ms: u64) -> Value {
    json!({ "delayMs": ms })
}

pub(crate) fn request(id: &str) -> Value {
    ev(
        "request",
        json!({"requestId": id, "kind": "permission", "title": "Run cargo test", "body": null,
               "options": [{"id": "allow", "label": "Allow"}, {"id": "deny", "label": "Deny"}]}),
    )
}

pub(crate) fn turn_done() -> Value {
    ev("turn_ended", json!({"reason": "done"}))
}

pub(crate) fn exited(reason: Value) -> Value {
    ev("exited", json!({ "reason": reason }))
}

pub(crate) async fn next(sub: &mut Subscription) -> Value {
    let event = tokio::time::timeout(WAIT, sub.next())
        .await
        .expect("no message came")
        .expect("cut off");
    serde_json::to_value(&*event).unwrap()
}

pub(crate) async fn until(
    sub: &mut Subscription,
    kind: &str,
    pick: impl Fn(&Value) -> bool,
) -> Vec<Value> {
    let mut seen = Vec::new();
    loop {
        let event = next(sub).await;
        let done = event["type"] == kind && pick(&event);
        seen.push(event);
        if done {
            return seen;
        }
    }
}

pub(crate) async fn until_kind(sub: &mut Subscription, kind: &str) -> Vec<Value> {
    until(sub, kind, |_| true).await
}

pub(crate) async fn ready_now(sub: &mut Subscription) -> Vec<Value> {
    let mut seen = Vec::new();
    loop {
        tokio::select! {
            biased;
            event = sub.next() => match event {
                Some(event) => seen.push(serde_json::to_value(&*event).unwrap()),
                None => return seen,
            },
            () = std::future::ready(()) => return seen,
        }
    }
}

pub(crate) fn kinds(events: &[Value]) -> Vec<&str> {
    events.iter().map(|e| e["type"].as_str().unwrap()).collect()
}

pub(crate) fn without_patches(events: Vec<Value>) -> Vec<Value> {
    events
        .into_iter()
        .filter(|e| e["type"] != "session.patch")
        .collect()
}

pub(crate) async fn subscribe(sessions: &Sessions) -> Subscription {
    let mut sub = sessions.subscribe(0, None);
    assert_eq!(next(&mut sub).await["type"], "hello");
    sub
}

pub(crate) async fn until_ended(sub: &mut Subscription, id: &str) -> Vec<Value> {
    until(sub, "session.updated", |e| {
        e["session"] == id && e["data"]["state"] == "ended"
    })
    .await
}

impl Fixture {
    pub(crate) async fn create(&self, sessions: &Sessions, text: &str) -> String {
        sessions
            .create(&self.ok.id, &self.work_str(), text)
            .await
            .unwrap()
            .id
    }
}

#[tokio::test]
async fn list_puts_live_sessions_first() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "a", START + 50);
    fx.add_row("01B", &fx.ok, S2, "b", START + 100);
    fx.write_script(live(
        json!({"agentSessionId": null}),
        on_prompt(json!([delay(1_000_000)])),
    ));
    let sessions = fx.open();
    let first = fx.create(&sessions, "one").await;
    fx.clock.advance(10);
    let second = fx.create(&sessions, "two").await;
    let (views, seq) = sessions.list().await.unwrap();
    assert_eq!(seq, sessions.seq());
    let ids: Vec<&str> = views.iter().map(|v| v.id.as_str()).collect();
    assert_eq!(ids, [second.as_str(), first.as_str(), "01B", "01A"]);
    let states: Vec<SessionState> = views.iter().map(|v| v.state).collect();
    assert_eq!(
        states,
        [
            SessionState::Running,
            SessionState::Running,
            SessionState::Ended,
            SessionState::Ended
        ]
    );
    assert_eq!(views[0].updated_at, START + 10);
    assert_eq!(views[1].updated_at, START);
}

#[tokio::test]
async fn create_starts_and_sends_the_first_prompt() {
    let fx = Fixture::new();
    fx.write_script(live(json!({}), json!({})));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let text = "Fix the bug\nmore";
    let view = sessions
        .create(&fx.ok.id, &fx.work_str(), text)
        .await
        .unwrap();
    assert_eq!(view.state, SessionState::Running);
    assert_eq!(view.title, "Fix the bug");
    assert_eq!(view.agent_session_id, AS);
    assert_eq!(view.agent_id, fx.ok.id);
    assert_eq!(view.updated_at, START);
    assert!(ulid::Ulid::from_string(&view.id).is_ok());
    assert_eq!(
        fx.rows(),
        vec![(
            view.id.clone(),
            fx.ok.id.clone(),
            AS.into(),
            "Fix the bug".into(),
            START
        )]
    );

    let events = without_patches(until_kind(&mut sub, "session.turn_started").await);
    assert_eq!(
        kinds(&events),
        [
            "session.added",
            "session.state",
            "session.prompt_queued",
            "session.user_message",
            "session.state",
            "session.turn_started"
        ]
    );
    assert!(events.iter().all(|e| e["session"] == view.id.as_str()));
    assert_eq!(events[0]["data"], serde_json::to_value(&view).unwrap());
    assert_eq!(events[0]["data"]["turnRunning"], false);
    assert_eq!(
        events[1]["data"],
        json!({"state": "running", "turnRunning": false, "background": [], "models": models(),
               "modes": modes(), "model": "default", "mode": "default",
               "efforts": efforts(), "effort": "low"})
    );
    assert_eq!(events[2]["data"], json!({"queueId": "p1", "text": text}));
    assert_eq!(events[3]["data"], json!({"queueId": "p1", "text": text}));
    assert_eq!(
        events[4]["data"],
        json!({"state": "running", "turnRunning": true, "background": [], "models": models(),
               "modes": modes(), "model": "default", "mode": "default",
               "efforts": efforts(), "effort": "low"})
    );
    assert_eq!(events[5]["data"], json!({}));

    let calls = fx.driver.calls();
    assert_eq!(
        calls,
        vec![
            ScriptCall::Start {
                cwd: fx.work.clone(),
                resume: None,
                dir: None,
                agent_mcp: None,
                plugins: None,
            },
            ScriptCall::Prompt {
                agent_session_id: AS.into(),
                text: text.into(),
                pictures: Vec::new(),
            },
        ]
    );
}

#[tokio::test]
async fn create_without_a_first_message() {
    let fx = Fixture::new();
    fx.write_script(live(json!({"agentSessionId": null}), json!({})));
    let sessions = fx.open();
    for text in ["", "  \n "] {
        let view = sessions
            .create(&fx.ok.id, &fx.work_str(), text)
            .await
            .unwrap();
        assert_eq!(view.state, SessionState::Running);
        assert_eq!(view.title, "");
    }
    let prompts = |calls: Vec<ScriptCall>| {
        calls
            .into_iter()
            .filter(|c| matches!(c, ScriptCall::Prompt { .. }))
            .count()
    };
    assert_eq!(prompts(fx.driver.calls()), 0, "only started, nothing sent");
    let id = fx.create(&sessions, "").await;
    sessions.prompt(&id, "First real\nmore", &[]).await.unwrap();
    sessions.prompt(&id, "Second", &[]).await.unwrap();
    let titles: Vec<String> = fx
        .rows()
        .into_iter()
        .filter(|r| r.0 == id)
        .map(|r| r.3)
        .collect();
    assert_eq!(titles, ["First real"]);
}

#[tokio::test]
async fn create_titles_from_the_first_line() {
    let fx = Fixture::new();
    fx.write_script(live(json!({"agentSessionId": null}), json!({})));
    let sessions = fx.open();
    let long: String = "é".repeat(100);
    let view = sessions
        .create(&fx.ok.id, &fx.work_str(), &format!("{long}\nsecond"))
        .await
        .unwrap();
    assert_eq!(view.title, "é".repeat(80));
    let view = sessions
        .create(&fx.ok.id, &fx.work_str(), "Windows line\r\nmore")
        .await
        .unwrap();
    assert_eq!(view.title, "Windows line");
}

#[tokio::test]
async fn create_errors() {
    let fx = Fixture::new();
    fx.write_script(live(json!({}), json!({})));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let work = fx.work_str();
    let ok = fx.ok.id.as_str();
    assert_eq!(
        sessions.create("nope", &work, "hi").await,
        Err(SessionError::AgentNotFound)
    );
    assert_eq!(
        sessions.create(&fx.off.id, &work, "hi").await,
        Err(SessionError::AgentUnavailable(fx.hint(&fx.off)))
    );
    assert_eq!(
        sessions.create(ok, "relative/x", "hi").await,
        Err(SessionError::CwdNotAbsolute("relative/x".into()))
    );
    let missing = fx.work.join("missing").to_string_lossy().into_owned();
    assert_eq!(
        sessions.create(ok, &missing, "hi").await,
        Err(SessionError::CwdNotFound(missing.clone()))
    );
    assert!(fx.driver.calls().is_empty());
    fx.write_script(live(
        json!({"error": {"kind": "spawn", "message": "x"}}),
        json!({}),
    ));
    assert_eq!(
        sessions.create(ok, &work, "hi").await,
        Err(SessionError::AgentStartFailed(
            "Couldn't start the CLI: x".into()
        ))
    );
    assert!(fx.rows().is_empty());
    assert!(ready_now(&mut sub).await.is_empty());
    assert!(sessions.list().await.unwrap().0.is_empty());

    sessions.shutdown(None).await;
    fx.write_script(live(json!({}), json!({})));
    assert_eq!(
        sessions.create(ok, &work, "  ").await,
        Err(SessionError::ShuttingDown)
    );
    assert_eq!(
        sessions.create(ok, &work, "hi").await,
        Err(SessionError::ShuttingDown)
    );
    assert_eq!(starts(&fx), 1);
}

#[tokio::test(start_paused = true)]
async fn create_gives_up_after_30_seconds() {
    let fx = Fixture::new();
    fx.write_script(live(json!({"hang": true}), json!({})));
    let sessions = fx.open();
    let before = tokio::time::Instant::now();
    assert_eq!(
        sessions.create(&fx.ok.id, &fx.work_str(), "hi").await,
        Err(SessionError::AgentStartFailed(
            "No reply within 30 seconds.".into()
        ))
    );
    assert!(before.elapsed() >= Duration::from_secs(30));
    assert!(before.elapsed() < Duration::from_secs(31));
    assert!(fx.rows().is_empty());
    assert!(sessions.list().await.unwrap().0.is_empty());
}

#[tokio::test]
async fn live_events_fold_into_items() {
    let fx = Fixture::new();
    let steps = json!([
        ev("text", json!({"messageId": "m1", "delta": "Hel"})),
        ev("text", json!({"messageId": "m1", "delta": "lo"})),
        ev(
            "tool_call",
            json!({"toolCallId": "t1", "title": "Read a.rs"})
        ),
        ev("tool_result", json!({"toolCallId": "t1", "ok": true})),
        turn_done(),
    ]);
    fx.write_script(live(json!({}), on_prompt(steps)));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "Fix").await;
    let events = without_patches(until_kind(&mut sub, "session.turn_ended").await);
    assert_eq!(
        kinds(&events),
        [
            "session.added",
            "session.state",
            "session.prompt_queued",
            "session.user_message",
            "session.state",
            "session.turn_started",
            "session.text",
            "session.text",
            "session.tool_call",
            "session.tool_result",
            "session.turn_ended"
        ]
    );
    assert!(events.iter().all(|e| e["session"] == id.as_str()));
    assert_eq!(
        events[6]["data"],
        json!({"messageId": "m1", "delta": "Hel"})
    );
    assert_eq!(
        events[8]["data"],
        json!({"toolCallId": "t1", "title": "Read a.rs", "kind": null, "target": null, "input": null, "diff": null, "todos": null, "truncated": false})
    );
    assert_eq!(
        events[9]["data"],
        json!({"toolCallId": "t1", "ok": true, "output": null, "diff": null, "title": null, "kind": null, "target": null, "todos": null, "truncated": false})
    );
    assert_eq!(events[10]["data"], json!({"reason": "done"}));

    let view = sessions.items(&id).await.unwrap();
    assert_eq!(
        view.items,
        vec![
            Item::User {
                text: "Fix".into(),
                sent: true,
                mid_turn: false,
                pictures: Vec::new(),
                mail: None,
                notes: Vec::new(),
            },
            Item::Assistant {
                text: "Hello".into(),
                message_id: Some("m1".into())
            },
            Item::plain_tool("Read a.rs", Some(true), Some("t1".into())),
        ]
    );
    assert!(!view.unavailable);
    assert!(view.pending.is_empty());
    assert!(view.queued.is_empty());
    assert!(!view.turn_running);
    assert_eq!(view.seq, sessions.seq());
    assert_eq!(view.session.id, id);
    assert_eq!(view.session.state, SessionState::Running);
    assert_eq!(view.model.as_deref(), Some("default"));
    assert_eq!(view.mode.as_deref(), Some("default"));
    assert_eq!(serde_json::to_value(&view.models).unwrap(), models());
    assert_eq!(serde_json::to_value(&view.modes).unwrap(), modes());
    assert_eq!(serde_json::to_value(&view.efforts).unwrap(), efforts());
    let json = serde_json::to_value(&view).unwrap();
    assert_eq!(json["turnRunning"], false);
    assert_eq!(json["queued"], json!([]));
    assert!(
        fx.driver
            .calls()
            .iter()
            .all(|c| !matches!(c, ScriptCall::History { .. }))
    );
    let rest = ready_now(&mut sub).await;
    for kind in ["session.ready", "session.history", "session.exited"] {
        assert!(!kinds(&events).contains(&kind));
        assert!(!kinds(&rest).contains(&kind));
    }
}

#[tokio::test(start_paused = true)]
async fn agent_exit_drops_and_cancels_then_ends() {
    let fx = Fixture::new();
    let steps = json!([
        request("q1"),
        delay(1000),
        exited(json!("exit code 1: boom"))
    ]);
    fx.write_script(live(json!({}), on_prompt(steps)));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    until_kind(&mut sub, "session.request").await;
    assert_eq!(
        sessions.prompt(&id, "more", &[]).await,
        Ok("p2".to_string())
    );
    let events = without_patches(until_ended(&mut sub, &id).await);
    let tail: Vec<&Value> = events
        .iter()
        .filter(|e| e["type"] != "session.state")
        .collect();
    assert_eq!(tail.len(), 4, "{events:?}");
    assert_eq!(tail[0]["type"], "session.prompt_queued");
    assert_eq!(tail[1]["type"], "session.prompt_dropped");
    assert_eq!(tail[1]["data"], json!({"queueId": "p2"}));
    assert_eq!(tail[2]["type"], "session.request_closed");
    assert_eq!(
        tail[2]["data"],
        json!({"requestId": "g1-q1", "outcome": "cancelled", "label": null})
    );
    assert_eq!(tail[3]["data"]["state"], "ended");
    assert_eq!(tail[3]["data"]["exitReason"], "exit code 1: boom");
    let (views, _) = sessions.list().await.unwrap();
    assert_eq!(views[0].state, SessionState::Ended);
    assert_eq!(views[0].exit_reason.as_deref(), Some("exit code 1: boom"));
    assert_eq!(
        sessions.prompt(&id, "again", &[]).await,
        Err(SessionError::SessionEnded)
    );

    fx.write_script(live(
        json!({"agentSessionId": S3}),
        on_prompt(json!([exited(Value::Null)])),
    ));
    let other = fx.create(&sessions, "go").await;
    let events = until_ended(&mut sub, &other).await;
    assert_eq!(events.last().unwrap()["data"]["exitReason"], Value::Null);
    let (views, _) = sessions.list().await.unwrap();
    let view = views.iter().find(|v| v.id == other).unwrap();
    assert_eq!(view.exit_reason, None);
}

#[tokio::test(start_paused = true)]
async fn title_and_time_follow_the_session() {
    let fx = Fixture::new();
    let steps = json!([
        ev("title", json!({"title": "Better"})),
        delay(1000),
        turn_done(),
        delay(1000),
        exited(Value::Null),
    ]);
    fx.write_script(live(json!({}), on_prompt(steps)));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "First").await;
    let events = until_kind(&mut sub, "session.updated").await;
    let updated = events.last().unwrap();
    assert_eq!(updated["data"]["title"], "Better");
    assert_eq!(updated["data"]["state"], "running");
    assert!(kinds(&events).contains(&"session.title"));
    assert_eq!(fx.rows()[0].3, "Better");
    fx.clock.advance(50);
    let events = without_patches(until_kind(&mut sub, "session.updated").await);
    assert_eq!(
        kinds(&events),
        ["session.turn_ended", "session.state", "session.updated"]
    );
    assert_eq!(events[2]["data"]["updatedAt"], START + 50);
    assert_eq!(events[2]["data"]["turnRunning"], false);
    assert_eq!(fx.rows()[0].4, START + 50);
    until_ended(&mut sub, &id).await;
    let (views, _) = sessions.list().await.unwrap();
    assert_eq!(views[0].title, "Better");
    assert_eq!(views[0].state, SessionState::Ended);
}

#[test]
fn titles() {
    use crate::sessions::live::title_of;
    assert_eq!(title_of("a\nb"), "a");
    assert_eq!(title_of("a\r\nb"), "a");
    assert_eq!(title_of("abc"), "abc");
    assert_eq!(title_of(&"x".repeat(81)), "x".repeat(80));
    assert_eq!(title_of("a\rb\nc"), "a\rb");
    assert_eq!(title_of("a\nb\n\n[File: /w/c.log]"), "a");
    assert_eq!(title_of("[File: /w/c.log]\n[File: /w/d.log]"), "c.log");
    assert_eq!(title_of("[File: /w"), "[File: /w");
}

pub(crate) fn allow(option: &str) -> hub_agent_base::session::Answer {
    hub_agent_base::session::Answer::Option {
        option_id: option.into(),
    }
}

pub(crate) fn prompts_sent(fx: &Fixture) -> Vec<String> {
    fx.driver
        .calls()
        .into_iter()
        .filter_map(|c| match c {
            ScriptCall::Prompt { text, .. } => Some(text),
            _ => None,
        })
        .collect()
}

fn count_calls(fx: &Fixture, pick: impl Fn(&ScriptCall) -> bool) -> usize {
    fx.driver.calls().iter().filter(|c| pick(c)).count()
}

#[tokio::test(start_paused = true)]
async fn prompts_queue_behind_the_running_turn() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "ended", START);
    fx.write_script(live(
        json!({}),
        on_prompt(json!([delay(1000), turn_done()])),
    ));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "one").await;
    until_kind(&mut sub, "session.turn_started").await;

    assert_eq!(
        sessions.prompt(&id, "  two  ", &[]).await,
        Ok("p2".to_string())
    );
    let now = ready_now(&mut sub).await;
    assert_eq!(kinds(&now), ["session.prompt_queued"]);
    assert_eq!(now[0]["data"], json!({"queueId": "p2", "text": "  two  "}));
    let view = sessions.items(&id).await.unwrap();
    assert_eq!(
        serde_json::to_value(&view.queued).unwrap(),
        json!([{"queueId": "p2", "text": "  two  "}])
    );
    assert!(view.turn_running);
    assert_eq!(prompts_sent(&fx), ["one"]);
    assert_eq!(prompts_added(&fx), pairs(&[("p2", "  two  ")]));

    let events = without_patches(until_kind(&mut sub, "session.user_message").await);
    assert_eq!(kinds(&events), ["session.user_message"]);
    assert_eq!(
        events[0]["data"],
        json!({"queueId": "p2", "text": "  two  ", "midTurn": true})
    );
    let events = without_patches(until_kind(&mut sub, "session.updated").await);
    assert_eq!(
        kinds(&events),
        ["session.turn_ended", "session.state", "session.updated"]
    );
    assert_eq!(events[1]["data"]["turnRunning"], false);
    assert_eq!(prompts_sent(&fx), ["one"]);

    assert_eq!(
        sessions.prompt(&id, "   ", &[]).await,
        Err(SessionError::EmptyPrompt)
    );
    assert_eq!(
        sessions.prompt("nope", "hi", &[]).await,
        Err(SessionError::SessionNotFound)
    );
    assert_eq!(
        sessions.prompt("01A", "hi", &[]).await,
        Err(SessionError::SessionEnded)
    );
}

#[tokio::test]
async fn interrupt_drops_the_queue_and_keeps_the_session() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "ended", START);
    let rules = json!({"prompts": [
        {"match": "quick", "steps": [turn_done()]},
        {"steps": [delay(100_000_000)]},
    ]});
    fx.write_script(live(json!({}), rules));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "quick").await;
    until_kind(&mut sub, "session.turn_ended").await;

    assert_eq!(sessions.interrupt(&id).await, Ok(()));
    let interrupts = |fx: &Fixture| count_calls(fx, |c| matches!(c, ScriptCall::Interrupt { .. }));
    assert_eq!(interrupts(&fx), 0);

    sessions.prompt(&id, "long", &[]).await.unwrap();
    assert_eq!(
        sessions.prompt(&id, "three", &[]).await,
        Ok("p3".to_string())
    );
    assert_eq!(
        sessions.prompt(&id, "four", &[]).await,
        Ok("p4".to_string())
    );
    until(&mut sub, "session.prompt_queued", |e| {
        e["data"]["queueId"] == "p4"
    })
    .await;
    assert_eq!(sessions.interrupt(&id).await, Ok(()));
    assert_eq!(interrupts(&fx), 1);
    let events = until_kind(&mut sub, "session.turn_ended").await;
    let dropped: Vec<&Value> = events
        .iter()
        .filter(|e| e["type"] == "session.prompt_dropped")
        .collect();
    assert_eq!(dropped.len(), 2);
    assert_eq!(dropped[0]["data"], json!({"queueId": "p3"}));
    assert_eq!(dropped[1]["data"], json!({"queueId": "p4"}));
    assert_eq!(
        events.last().unwrap()["data"],
        json!({"reason": "interrupted"})
    );

    let view = sessions.items(&id).await.unwrap();
    assert!(view.queued.is_empty());
    assert!(!view.turn_running);
    assert_eq!(view.session.state, SessionState::Running);
    let not_sent: Vec<&Item> = view
        .items
        .iter()
        .filter(|i| matches!(i, Item::User { sent: false, .. }))
        .collect();
    assert_eq!(
        not_sent,
        [
            &Item::User {
                text: "three".into(),
                sent: false,
                mid_turn: false,
                pictures: Vec::new(),
                mail: None,
                notes: Vec::new(),
            },
            &Item::User {
                text: "four".into(),
                sent: false,
                mid_turn: false,
                pictures: Vec::new(),
                mail: None,
                notes: Vec::new(),
            }
        ]
    );
    assert!(view.items.contains(&Item::Notice {
        text: "Interrupted.".into(),
    }));
    assert_eq!(
        sessions.prompt(&id, "again", &[]).await,
        Ok("p5".to_string())
    );
    until_kind(&mut sub, "session.user_message").await;

    assert_eq!(
        sessions.interrupt("01A").await,
        Err(SessionError::SessionEnded)
    );
    assert_eq!(
        sessions.interrupt("nope").await,
        Err(SessionError::SessionNotFound)
    );
}

#[tokio::test(start_paused = true)]
async fn interrupt_reports_agent_errors() {
    let fx = Fixture::new();
    let turn = json!({"prompts": [{"steps": []}], "addPrompts": [{"read": "never"}]});
    let with_interrupt = |interrupt: Value| {
        let mut rest = turn.clone();
        rest["interrupt"] = interrupt;
        live(json!({"agentSessionId": null}), rest)
    };
    fx.write_script(with_interrupt(
        json!({"reply": "reject", "message": "busy"}),
    ));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "one").await;
    sessions.prompt(&id, "two", &[]).await.unwrap();
    assert_eq!(
        sessions.interrupt(&id).await,
        Err(SessionError::AgentError("busy".into()))
    );
    let events = ready_now(&mut sub).await;
    assert!(
        events.iter().all(|e| e["type"] != "session.prompt_dropped"),
        "{events:?}"
    );
    assert_eq!(
        queued_json(&sessions, &id).await,
        json!([{"queueId": "p2", "text": "two"}])
    );

    fx.write_script(with_interrupt(json!({"reply": "hang"})));
    let before = tokio::time::Instant::now();
    let waiting = {
        let (sessions, id) = (sessions.clone(), id.clone());
        tokio::spawn(async move { sessions.interrupt(&id).await })
    };
    tokio::task::yield_now().await;
    assert_eq!(
        sessions.prompt(&id, "three", &[]).await,
        Ok("p3".to_string())
    );
    until_kind(&mut sub, "session.prompt_queued").await;
    let view = sessions.items(&id).await.unwrap();
    assert_eq!(view.queued.len(), 2);
    assert!(!waiting.is_finished());
    assert_eq!(
        waiting.await.unwrap(),
        Err(SessionError::AgentError(
            "no reply to interrupt within 8s".into()
        ))
    );
    assert!(before.elapsed() >= Duration::from_secs(8));
    assert!(before.elapsed() < Duration::from_secs(9));

    let mut rest = json!({"prompts": [{"steps": [delay(3000), exited(json!("boom"))]}]});
    rest["interrupt"] = json!({"reply": "hang"});
    fx.write_script(live(json!({"agentSessionId": null}), rest));
    let other = fx.create(&sessions, "go").await;
    assert_eq!(
        sessions.interrupt(&other).await,
        Err(SessionError::SessionEnded)
    );
}

#[tokio::test]
async fn turn_end_closes_leftover_requests() {
    let fx = Fixture::new();
    fx.write_script(live(
        json!({}),
        on_prompt(json!([request("q1"), turn_done()])),
    ));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    let events = without_patches(until_kind(&mut sub, "session.updated").await);
    let tail: Vec<&Value> = events
        .iter()
        .skip_while(|e| e["type"] != "session.request")
        .collect();
    assert_eq!(
        kinds(&tail.iter().map(|e| (*e).clone()).collect::<Vec<_>>()),
        [
            "session.request",
            "session.state",
            "session.request_closed",
            "session.turn_ended",
            "session.state",
            "session.state",
            "session.updated"
        ]
    );
    assert_eq!(tail[0]["data"]["requestId"], "g1-q1");
    assert_eq!(tail[1]["data"]["state"], "waiting");
    assert_eq!(tail[1]["data"]["turnRunning"], true);
    assert_eq!(
        tail[2]["data"],
        json!({"requestId": "g1-q1", "outcome": "cancelled", "label": null})
    );
    assert_eq!(tail[4]["data"]["state"], "waiting");
    assert_eq!(tail[4]["data"]["turnRunning"], false);
    assert_eq!(tail[5]["data"]["state"], "running");
    assert_eq!(tail[5]["data"]["turnRunning"], false);
    let view = sessions.items(&id).await.unwrap();
    assert!(view.pending.is_empty());
    assert_eq!(view.session.state, SessionState::Running);
    assert!(view.items.contains(&Item::Request {
        kind: hub_agent_base::session::RequestKind::Permission,
        title: "Run cargo test".into(),
        label: None,
        by: None,
    }));
    let calls = fx.driver.calls();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert!(matches!(calls[0], ScriptCall::Start { .. }));
    assert!(matches!(calls[1], ScriptCall::Prompt { .. }));
}

#[tokio::test]
async fn answers_check_and_strip_the_generation() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "ended", START);
    let mut rest = on_prompt(json!([request("q1")]));
    rest["answers"] = json!([{"steps": [request("q2")]}]);
    fx.write_script(live(json!({}), rest));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    let events = until_kind(&mut sub, "session.state").await;
    assert_eq!(events.last().unwrap()["data"]["state"], "running");
    let events = until(&mut sub, "session.state", |e| {
        e["data"]["state"] == "waiting"
    })
    .await;
    let asked = events
        .iter()
        .find(|e| e["type"] == "session.request")
        .unwrap();
    assert_eq!(asked["data"]["requestId"], "g1-q1");
    assert_eq!(asked["data"]["title"], "Run cargo test");
    let view = sessions.items(&id).await.unwrap();
    assert_eq!(view.pending.len(), 1);
    assert_eq!(view.pending[0].request_id, "g1-q1");
    assert_eq!(view.session.state, SessionState::Waiting);
    let (list, _) = sessions.list().await.unwrap();
    assert_eq!(list[0].id, id);
    assert_eq!(list[0].state, SessionState::Waiting);

    assert_eq!(sessions.answer(&id, "g1-q1", allow("allow")).await, Ok(()));
    let answer = fx
        .driver
        .calls()
        .into_iter()
        .find_map(|c| match c {
            ScriptCall::Answer { request_id, .. } => Some(request_id),
            _ => None,
        })
        .unwrap();
    assert_eq!(answer, "q1");
    let events = until(&mut sub, "session.state", |e| {
        e["data"]["state"] == "running"
    })
    .await;
    assert_eq!(kinds(&events), ["session.request_closed", "session.state"]);
    assert_eq!(
        events[0]["data"],
        json!({"requestId": "g1-q1", "outcome": "answered", "label": "Allow"})
    );
    assert_eq!(
        sessions.answer(&id, "g1-q1", allow("allow")).await,
        Err(SessionError::AlreadyAnswered)
    );

    until_kind(&mut sub, "session.request").await;
    let answers = |fx: &Fixture| count_calls(fx, |c| matches!(c, ScriptCall::Answer { .. }));
    assert_eq!(
        sessions.answer(&id, "g1-q2", allow("nope")).await,
        Err(SessionError::BadAnswer)
    );
    assert_eq!(answers(&fx), 1);
    for missing in ["g1-q9", "q2", "g-q2", "gx-q2", "g1-", "g1q2", ""] {
        assert_eq!(
            sessions.answer(&id, missing, allow("allow")).await,
            Err(SessionError::RequestNotFound),
            "{missing}"
        );
    }
    assert_eq!(
        sessions.answer(&id, "g2-q2", allow("allow")).await,
        Err(SessionError::AlreadyAnswered)
    );
    assert_eq!(answers(&fx), 1);
    assert_eq!(sessions.answer(&id, "g1-q2", allow("deny")).await, Ok(()));
    assert_eq!(answers(&fx), 2);

    sessions.end(&id).await.unwrap();
    until_ended(&mut sub, &id).await;
    let mut script = live(json!({}), on_prompt(json!([request("q1")])));
    script["history"] = json!({ AS: {"items": []} });
    fx.write_script(script);
    sessions.resume(&id, None).await.unwrap();
    assert_eq!(
        sessions.answer(&id, "g1-q1", allow("allow")).await,
        Err(SessionError::AlreadyAnswered)
    );
    assert_eq!(
        sessions.answer(&id, "g2-q1", allow("allow")).await,
        Err(SessionError::RequestNotFound)
    );

    assert_eq!(
        sessions.answer("01A", "g1-q1", allow("allow")).await,
        Err(SessionError::SessionEnded)
    );
    assert_eq!(
        sessions.answer("nope", "g1-q1", allow("allow")).await,
        Err(SessionError::SessionNotFound)
    );
}

async fn switch(
    sessions: &Sessions,
    id: &str,
    key: &str,
    value: &str,
) -> Result<String, SessionError> {
    match key {
        "setModel" => sessions.set_model(id, value).await,
        "setMode" => sessions.set_mode(id, value).await,
        _ => sessions.set_effort(id, value).await,
    }
}

async fn check_switch(
    key: &str,
    unknown: SessionError,
    name: &str,
    [event, field]: [&str; 2],
    [first, value]: [&str; 2],
) {
    let fx = Fixture::new();
    let script = |reply: Value, steps: Value| {
        let mut rest = on_prompt(steps);
        rest[key] = reply;
        live(json!({"agentSessionId": null}), rest)
    };
    let is_switch = |c: &ScriptCall| {
        matches!(
            c,
            ScriptCall::SetModel { .. } | ScriptCall::SetMode { .. } | ScriptCall::SetEffort { .. }
        )
    };
    fx.write_script(script(json!({"reply": "ok"}), json!([])));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "one").await;

    assert_eq!(
        switch(&sessions, &id, key, "turbo").await,
        Err(unknown.clone())
    );
    assert_eq!(count_calls(&fx, is_switch), 0);
    assert_eq!(
        switch(&sessions, &id, key, value).await,
        Ok(value.to_string())
    );
    let events = until_kind(&mut sub, event).await;
    let mut data = json!({ field: value });
    if key == "setEffort" {
        data["efforts"] = efforts();
    }
    assert_eq!(events.last().unwrap()["data"], data);
    let view = sessions.items(&id).await.unwrap();
    let current = match key {
        "setModel" => view.model,
        "setMode" => view.mode,
        _ => view.effort,
    };
    assert_eq!(current.as_deref(), Some(value));

    fx.write_script(script(
        json!({"reply": "reject", "message": "no"}),
        json!([]),
    ));
    assert_eq!(
        switch(&sessions, &id, key, first).await,
        Err(SessionError::AgentRejected("no".into()))
    );

    fx.write_script(script(json!({"reply": "hang"}), json!([])));
    let before = tokio::time::Instant::now();
    let waiting = {
        let (sessions, id) = (sessions.clone(), id.clone());
        let (key, first) = (key.to_string(), first.to_string());
        tokio::spawn(async move { switch(&sessions, &id, &key, &first).await })
    };
    tokio::task::yield_now().await;
    let prompting = {
        let (sessions, id) = (sessions.clone(), id.clone());
        tokio::spawn(async move { sessions.prompt(&id, "two", &[]).await })
    };
    assert_eq!(prompting.await.unwrap(), Ok("p2".to_string()));
    let events = until_kind(&mut sub, "session.prompt_queued").await;
    assert_eq!(events.last().unwrap()["data"]["queueId"], "p2");
    assert!(!waiting.is_finished());
    assert_eq!(
        waiting.await.unwrap(),
        Err(SessionError::AgentRejected(format!(
            "no reply to {name} within 8s"
        )))
    );
    assert!(before.elapsed() >= Duration::from_secs(8));
    assert!(before.elapsed() < Duration::from_secs(9));

    fx.write_script(script(
        json!({"reply": "hang"}),
        json!([delay(3000), exited(json!("boom"))]),
    ));
    let other = fx.create(&sessions, "go").await;
    assert_eq!(
        switch(&sessions, &other, key, first).await,
        Err(SessionError::SessionEnded)
    );
    assert_eq!(
        switch(&sessions, &other, key, first).await,
        Err(SessionError::SessionEnded)
    );
}

#[tokio::test(start_paused = true)]
async fn switching_waits_for_the_agent_while_events_flow() {
    check_switch(
        "setModel",
        SessionError::UnknownModel,
        "set_model",
        ["session.model_changed", "model"],
        ["default", "fast"],
    )
    .await;
    check_switch(
        "setMode",
        SessionError::UnknownMode,
        "set_mode",
        ["session.mode_changed", "mode"],
        ["default", "auto"],
    )
    .await;
    check_switch(
        "setEffort",
        SessionError::UnknownEffort,
        "set_effort",
        ["session.effort_changed", "effort"],
        ["low", "high"],
    )
    .await;
}

#[tokio::test(start_paused = true)]
async fn listing_waits_for_the_agent_while_events_flow() {
    let fx = Fixture::new();
    let mut rest = on_prompt(json!([
        ev("text", json!({"messageId": "m1", "delta": "one"})),
        delay(2_000),
        ev("text", json!({"messageId": "m1", "delta": "two"})),
        request("r1"),
    ]));
    rest["answers"] = json!([{"steps": [
        ev("text", json!({"messageId": "m2", "delta": "three"})),
        turn_done(),
    ]}]);
    rest["listExisting"] = json!({"reply": "ok", "delayMs": 1_000, "existing": [
        {"agentSessionId": S1, "title": "T", "updatedAt": 1},
    ]});
    fx.write_script(live(json!({}), rest));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "Go").await;
    until_kind(&mut sub, "session.text").await;

    let work = fx.work_str();
    let listing = sessions.existing(&fx.ok.id, &work, Some(&id));
    tokio::pin!(listing);
    let meanwhile = tokio::select! {
        biased;
        found = &mut listing => panic!("listed before the events: {found:?}"),
        events = until_kind(&mut sub, "session.request") => events,
    };
    assert_eq!(meanwhile[0]["type"], "session.text");
    assert_eq!(meanwhile[0]["data"]["delta"], "two");
    let found = listing.await.unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].agent_session_id, S1);
    assert_eq!(
        count_calls(&fx, |c| matches!(c, ScriptCall::ListExisting { .. })),
        0
    );
    assert!(listed(sessions.list().await.unwrap().0, &id).turn_running);

    sessions.answer(&id, "g1-r1", allow("allow")).await.unwrap();
    let rest = until_kind(&mut sub, "session.turn_ended").await;
    assert_eq!(rest.last().unwrap()["data"], json!({"reason": "done"}));
    assert!(rest.iter().any(|e| e["data"]["delta"] == "three"));
}

fn history_items() -> Value {
    json!([{"type": "user", "text": "hi"}, {"type": "assistant", "text": "hello"}])
}

fn resumable(delay_ms: u64, ids: &[&str]) -> Value {
    let mut script = live(
        json!({"agentSessionId": null, "delayMs": delay_ms}),
        on_prompt(json!([])),
    );
    let mut history = json!({});
    for id in ids {
        history[*id] = json!({"items": history_items()});
    }
    script["history"] = history;
    script
}

fn starts(fx: &Fixture) -> usize {
    count_calls(fx, |c| matches!(c, ScriptCall::Start { .. }))
}

fn kills_of(fx: &Fixture, agent_session_id: &str) -> usize {
    count_calls(
        fx,
        |c| matches!(c, ScriptCall::Kill { agent_session_id: a } if a == agent_session_id),
    )
}

fn closes(fx: &Fixture) -> usize {
    count_calls(fx, |c| matches!(c, ScriptCall::Close { .. }))
}

pub(crate) async fn sync(sessions: &Sessions, id: &str) {
    let _ = sessions.items(id).await;
}

#[tokio::test(start_paused = true)]
async fn create_races_with_remove_agent() {
    let fx = Fixture::new();
    fx.write_script(live(json!({"delayMs": 1000}), json!({})));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let creating = {
        let (sessions, agent, work) = (sessions.clone(), fx.ok.id.clone(), fx.work_str());
        tokio::spawn(async move { sessions.create(&agent, &work, "hi").await })
    };
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(sessions.remove_agent(&fx.ok.id).await, Ok(()));
    assert_eq!(creating.await.unwrap(), Err(SessionError::AgentNotFound));
    let calls = fx.driver.calls();
    assert_eq!(
        calls.last(),
        Some(&ScriptCall::Kill {
            agent_session_id: AS.into()
        })
    );
    assert!(fx.rows().is_empty());
    assert!(
        !kinds(&ready_now(&mut sub).await).contains(&"session.added"),
        "no session.added"
    );

    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "t", START);
    fx.write_script(resumable(1000, &[S1]));
    let sessions = fx.open();
    let resuming = {
        let sessions = sessions.clone();
        tokio::spawn(async move { sessions.resume("01A", None).await })
    };
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(sessions.remove_agent(&fx.ok.id).await, Ok(()));
    assert_eq!(resuming.await.unwrap(), Err(SessionError::AgentNotFound));
    assert_eq!(kills_of(&fx, S1), 1);
    assert!(sessions.live().entries.is_empty());
    assert!(fx.rows().is_empty());

    let fx = Fixture::new();
    let mut script = live(json!({}), on_prompt(json!([])));
    script["live"]["close"] = json!({"exit": false});
    fx.write_script(script);
    let sessions = fx.open();
    fx.create(&sessions, "first").await;
    let removing = {
        let (sessions, agent) = (sessions.clone(), fx.ok.id.clone());
        tokio::spawn(async move { sessions.remove_agent(&agent).await })
    };
    while closes(&fx) == 0 {
        tokio::task::yield_now().await;
    }
    assert_eq!(
        sessions.create(&fx.ok.id, &fx.work_str(), "second").await,
        Err(SessionError::AgentNotFound)
    );
    assert_eq!(starts(&fx), 1);
    assert_eq!(removing.await.unwrap(), Ok(()));
    assert_eq!(kills_of(&fx, AS), 1);
}

#[tokio::test(start_paused = true)]
async fn prompts_wait_for_the_start() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "t", START);
    fx.write_script(resumable(500, &[S1]));
    let sessions = fx.open();
    let resuming = {
        let sessions = sessions.clone();
        tokio::spawn(async move { sessions.resume("01A", None).await })
    };
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(starts(&fx), 1);
    assert_eq!(
        sessions.prompt("01A", "more", &[]).await,
        Ok("p1".to_string())
    );
    assert_eq!(
        resuming.await.unwrap().unwrap().state,
        SessionState::Running
    );
    let calls = fx.driver.calls();
    let start = calls
        .iter()
        .position(|c| matches!(c, ScriptCall::Start { .. }))
        .unwrap();
    let prompt = calls
        .iter()
        .position(|c| matches!(c, ScriptCall::Prompt { .. }))
        .unwrap();
    assert!(start < prompt, "{calls:?}");
}

#[tokio::test]
async fn end_closes_and_is_idempotent() {
    let fx = Fixture::new();
    fx.write_script(live(json!({}), on_prompt(json!([]))));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    assert_eq!(sessions.end(&id).await, Ok(()));
    let events = until_ended(&mut sub, &id).await;
    let ended = events.last().unwrap();
    assert_eq!(ended["data"]["state"], "ended");
    assert_eq!(ended["data"]["exitReason"], Value::Null);
    assert_eq!(closes(&fx), 1);
    assert_eq!(kills_of(&fx, AS), 0);
    assert_eq!(sessions.end(&id).await, Ok(()));
    assert_eq!(closes(&fx), 1);
    assert_eq!(
        sessions.end("nope").await,
        Err(SessionError::SessionNotFound)
    );
    let (views, _) = sessions.list().await.unwrap();
    assert_eq!(views[0].state, SessionState::Ended);
    assert_eq!(views[0].exit_reason, None);
}

#[tokio::test(start_paused = true)]
async fn end_kills_after_ten_seconds() {
    let fx = Fixture::new();
    let mut script = live(json!({"agentSessionId": null}), on_prompt(json!([])));
    script["live"]["close"] = json!({"exit": false});
    fx.write_script(script);
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    let other = fx.create(&sessions, "go").await;
    let agent_id = |id: &str| {
        let rows = fx.rows();
        rows.into_iter().find(|r| r.0 == id).unwrap().2
    };
    let (ended_one, interrupted_one) = (agent_id(&id), agent_id(&other));

    assert_eq!(sessions.end(&id).await, Ok(()));
    sync(&sessions, &id).await;
    assert_eq!(closes(&fx), 1);
    tokio::time::advance(Duration::from_millis(9900)).await;
    sync(&sessions, &id).await;
    assert_eq!(kills_of(&fx, &ended_one), 0);
    let (views, _) = sessions.list().await.unwrap();
    assert_eq!(
        views.iter().find(|v| v.id == id).unwrap().state,
        SessionState::Running
    );
    tokio::time::advance(Duration::from_millis(200)).await;
    let events = until_ended(&mut sub, &id).await;
    assert_eq!(kills_of(&fx, &ended_one), 1);
    assert_eq!(events.last().unwrap()["data"]["exitReason"], Value::Null);

    assert_eq!(sessions.interrupt(&other).await, Ok(()));
    tokio::time::advance(Duration::from_secs(20)).await;
    sync(&sessions, &other).await;
    assert_eq!(kills_of(&fx, &interrupted_one), 0);
    let (views, _) = sessions.list().await.unwrap();
    assert_eq!(
        views.iter().find(|v| v.id == other).unwrap().state,
        SessionState::Running
    );
}

#[tokio::test(start_paused = true)]
async fn resume_starts_once() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "a", START);
    fx.add_row("01B", &fx.ok, S2, "b", START);
    fx.write_script(resumable(0, &[S1, S2]));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let view = sessions.resume("01A", None).await.unwrap();
    assert_eq!(view.state, SessionState::Running);
    assert_eq!(view.id, "01A");
    assert_eq!(
        fx.driver.calls()[0],
        ScriptCall::Start {
            cwd: fx.work.clone(),
            resume: Some(S1.into()),
            dir: None,
            agent_mcp: None,
            plugins: None,
        }
    );
    let events = until_kind(&mut sub, "session.updated").await;
    assert_eq!(events.last().unwrap()["session"], "01A");
    assert_eq!(events.last().unwrap()["data"]["state"], "running");
    let items = sessions.items("01A").await.unwrap();
    let history: Vec<Item> = serde_json::from_value(history_items()).unwrap();
    assert_eq!(items.items[..2], history[..]);
    assert!(
        fx.driver
            .calls()
            .iter()
            .all(|c| !matches!(c, ScriptCall::History { .. }))
    );

    let again = sessions.resume("01A", None).await.unwrap();
    assert_eq!(again.state, SessionState::Running);
    assert_eq!(starts(&fx), 1);

    fx.write_script(resumable(500, &[S1, S2]));
    let (a, b) = tokio::join!(sessions.resume("01B", None), sessions.resume("01B", None));
    assert_eq!(a.unwrap().state, SessionState::Running);
    assert_eq!(b.unwrap().state, SessionState::Running);
    assert_eq!(starts(&fx), 2);
}

#[tokio::test(start_paused = true)]
async fn resume_errors() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.off, S1, "off", START);
    fx.add_row("01C", &fx.ok, S3, "no history", START);
    let gone = fx.work.join("gone");
    std::fs::create_dir_all(&gone).unwrap();
    let gone_str = gone.to_string_lossy().into_owned();
    fx.conn()
        .execute(
            "INSERT INTO sessions (id, agent_id, agent_session_id, cwd, title, updated_at)
             VALUES ('01B', ?1, ?2, ?3, 'gone', ?4)",
            rusqlite::params![fx.ok.id, S2, gone_str, START],
        )
        .unwrap();
    std::fs::remove_dir(&gone).unwrap();
    fx.write_script(resumable(0, &[S1, S2]));
    let sessions = fx.open();
    assert_eq!(
        sessions.resume("01A", None).await,
        Err(SessionError::AgentUnavailable(fx.hint(&fx.off)))
    );
    let err = sessions.resume("01B", None).await.unwrap_err();
    assert_eq!(err, SessionError::ResumeCwdNotFound(gone_str.clone()));
    assert_eq!(starts(&fx), 0);
    assert_eq!(
        sessions.resume("01C", None).await,
        Err(SessionError::AgentStartFailed(
            "This session's history is no longer available.".into()
        ))
    );
    assert_eq!(
        sessions.resume("nope", None).await,
        Err(SessionError::SessionNotFound)
    );

    let mut script = live(json!({}), on_prompt(json!([])));
    script["live"]["close"] = json!({"exit": false});
    fx.write_script(script);
    let id = fx.create(&sessions, "go").await;
    let deleting = {
        let (sessions, id) = (sessions.clone(), id.clone());
        tokio::spawn(async move { sessions.delete(&id).await })
    };
    while closes(&fx) == 0 {
        tokio::task::yield_now().await;
    }
    assert_eq!(
        sessions.resume(&id, None).await,
        Err(SessionError::SessionNotFound)
    );
    assert_eq!(deleting.await.unwrap(), Ok(()));

    sessions.shutdown(None).await;
    fx.write_script(resumable(0, &[S1, S2, S3]));
    assert_eq!(
        sessions.resume("01C", None).await,
        Err(SessionError::ShuttingDown)
    );
}

#[tokio::test(start_paused = true)]
async fn delete_and_remove_agent_end_live_sessions_first() {
    let fx = Fixture::new();
    fx.write_script(live(json!({"agentSessionId": null}), on_prompt(json!([]))));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;

    let id = fx.create(&sessions, "go").await;
    assert_eq!(sessions.delete(&id).await, Ok(()));
    assert_eq!(closes(&fx), 1);
    assert!(fx.rows().is_empty());
    let events = until_kind(&mut sub, "session.removed").await;
    assert_eq!(events.last().unwrap()["session"], id.as_str());
    assert_eq!(events.last().unwrap()["data"], json!({}));
    let updated = events
        .iter()
        .rposition(|e| e["type"] == "session.updated")
        .unwrap();
    assert_eq!(events[updated]["data"]["state"], "ended");

    fx.add_row("01A", &fx.ok, S1, "t", START);
    fx.write_script(resumable(500, &[S1]));
    let resuming = {
        let sessions = sessions.clone();
        tokio::spawn(async move { sessions.resume("01A", None).await })
    };
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(sessions.delete("01A").await, Ok(()));
    assert!(fx.rows().is_empty());
    let calls = fx.driver.calls();
    let start = calls
        .iter()
        .rposition(|c| {
            matches!(
                c,
                ScriptCall::Start {
                    resume: Some(_),
                    ..
                }
            )
        })
        .unwrap();
    assert!(
        matches!(&calls[start + 1], ScriptCall::Close { agent_session_id } if agent_session_id == S1),
        "{calls:?}"
    );
    assert!(resuming.await.unwrap().is_ok());
    until(&mut sub, "session.removed", |e| e["session"] == "01A").await;

    fx.write_script(live(json!({"agentSessionId": null}), on_prompt(json!([]))));
    let one = fx.create(&sessions, "one").await;
    let two = fx.create(&sessions, "two").await;
    fx.add_row("01B", &fx.ok, S2, "ended", START);
    fx.add_row("01C", &fx.off, S3, "other agent", START);
    let before = closes(&fx);
    assert_eq!(sessions.remove_agent(&fx.ok.id).await, Ok(()));
    assert_eq!(closes(&fx), before + 2);
    let rows = fx.rows();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, "01C");
    assert!(matches!(
        hub_agent_base::registry::record(&fx.conn(), &fx.ok.id),
        Err(hub_agent_base::AgentError::NotFound)
    ));
    let events = ready_now(&mut sub).await;
    let mut removed: Vec<&str> = events
        .iter()
        .filter(|e| e["type"] == "session.removed")
        .map(|e| e["session"].as_str().unwrap())
        .collect();
    removed.sort_unstable();
    let mut expected = vec![one.as_str(), two.as_str(), "01B"];
    expected.sort_unstable();
    assert_eq!(removed, expected);
    assert_eq!(
        sessions.remove_agent(&fx.ok.id).await,
        Err(SessionError::RemoveAgentNotFound)
    );

    fx.write_script(json!({"existing": [{"agentSessionId": S1, "title": "T", "updatedAt": 1}]}));
    let view = sessions
        .import(&fx.off.id, S1, &fx.work_str(), None)
        .await
        .unwrap_err();
    assert!(matches!(view, SessionError::AgentUnavailable(_)));
    let alt = fx.add_agent(".claude-alt", "alt", true);
    let view = sessions
        .import(&alt.id, S1, &fx.work_str(), None)
        .await
        .unwrap();
    let events = until_kind(&mut sub, "session.added").await;
    let added = events.last().unwrap();
    assert_eq!(added["session"], view.id.as_str());
    assert_eq!(added["data"]["state"], "ended");
    assert_eq!(added["data"]["exitReason"], Value::Null);
    assert_eq!(added["data"], serde_json::to_value(&view).unwrap());
}

struct ByFolder {
    main: std::sync::Arc<hub_agent_base::session::script::ScriptDriver>,
    other: std::sync::Arc<hub_agent_base::session::script::ScriptDriver>,
    other_cwd: std::path::PathBuf,
}

#[async_trait::async_trait]
impl hub_agent_base::session::SessionDriver for ByFolder {
    async fn history(
        &self,
        ctx: hub_agent_base::session::AgentCtx<'_>,
        agent_session_id: &str,
        cwd: &std::path::Path,
    ) -> Result<hub_agent_base::session::Transcript, hub_agent_base::session::DriverError> {
        self.main.history(ctx, agent_session_id, cwd).await
    }

    async fn list_existing(
        &self,
        ctx: hub_agent_base::session::AgentCtx<'_>,
        cwd: &std::path::Path,
    ) -> Result<Vec<hub_agent_base::session::ExistingSession>, hub_agent_base::session::DriverError>
    {
        self.main.list_existing(ctx, cwd).await
    }

    async fn start(
        &self,
        ctx: hub_agent_base::session::AgentCtx<'_>,
        spec: hub_agent_base::session::StartSpec,
    ) -> Result<Box<dyn hub_agent_base::session::LiveSession>, hub_agent_base::session::DriverError>
    {
        if spec.cwd == self.other_cwd {
            self.other.start(ctx, spec).await
        } else {
            self.main.start(ctx, spec).await
        }
    }
}

#[tokio::test(start_paused = true)]
async fn shutdown_ends_everything_within_four_seconds() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "ended", START);
    let other_cwd = fx.work.join("other");
    std::fs::create_dir_all(&other_cwd).unwrap();
    let other_script = fx.script.with_file_name("other.json");
    let mut script = live(json!({"agentSessionId": S3}), on_prompt(json!([])));
    script["live"]["close"] = json!({"exit": false});
    std::fs::write(&other_script, script.to_string()).unwrap();
    let other = std::sync::Arc::new(hub_agent_base::session::script::ScriptDriver::new(
        other_script,
    ));
    let driver = std::sync::Arc::new(ByFolder {
        main: fx.driver.clone(),
        other: other.clone(),
        other_cwd: other_cwd.clone(),
    });
    let sessions = fx.open_with(Some(fx.env()), driver);
    let mut sub = subscribe(&sessions).await;

    fx.write_script(live(json!({"agentSessionId": S2}), on_prompt(json!([]))));
    let ends = fx.create(&sessions, "ends").await;
    let stays = sessions
        .create(&fx.ok.id, &other_cwd.to_string_lossy(), "stays")
        .await
        .unwrap()
        .id;
    fx.write_script(live(
        json!({"agentSessionId": null, "delayMs": 60_000}),
        on_prompt(json!([])),
    ));
    let starting = {
        let (sessions, agent, work) = (sessions.clone(), fx.ok.id.clone(), fx.work_str());
        tokio::spawn(async move { sessions.create(&agent, &work, "late").await })
    };
    while starts(&fx) < 2 {
        tokio::task::yield_now().await;
    }

    let before = tokio::time::Instant::now();
    sessions.shutdown(None).await;
    let took = before.elapsed();
    assert!(took >= Duration::from_secs(3), "{took:?}");
    assert!(took < Duration::from_secs(4), "{took:?}");
    let count = |driver: &hub_agent_base::session::script::ScriptDriver,
                 pick: fn(&ScriptCall) -> bool| {
        driver.calls().iter().filter(|c| pick(c)).count()
    };
    let close: fn(&ScriptCall) -> bool = |c| matches!(c, ScriptCall::Close { .. });
    let kill: fn(&ScriptCall) -> bool = |c| matches!(c, ScriptCall::Kill { .. });
    assert_eq!(count(&fx.driver, close), 1);
    assert_eq!(count(&fx.driver, kill), 0);
    assert_eq!(count(&other, close), 1);
    assert_eq!(count(&other, kill), 1);
    assert_eq!(starting.await.unwrap(), Err(SessionError::ShuttingDown));
    let rows: Vec<String> = fx.rows().into_iter().map(|r| r.0).collect();
    assert_eq!(rows.len(), 3);
    assert!(rows.contains(&ends) && rows.contains(&stays));
    let events = ready_now(&mut sub).await;
    let added = events
        .iter()
        .filter(|e| e["type"] == "session.added")
        .count();
    assert_eq!(added, 2);
    let (views, _) = sessions.list().await.unwrap();
    assert!(views.iter().all(|v| v.state == SessionState::Ended));
    assert!(views.iter().all(|v| v.exit_reason.is_none()));

    assert_eq!(
        sessions.create(&fx.ok.id, &fx.work_str(), "hi").await,
        Err(SessionError::ShuttingDown)
    );
    assert_eq!(
        sessions.resume("01A", None).await,
        Err(SessionError::ShuttingDown)
    );
}

#[tokio::test]
async fn after_a_restart_everything_is_ended() {
    let fx = Fixture::new();
    let sessions = fx.open();
    fx.write_script(live(json!({"agentSessionId": S2}), on_prompt(json!([]))));
    fx.create(&sessions, "one").await;
    let mut script = live(
        json!({"agentSessionId": S3}),
        on_prompt(json!([exited(json!("exit code 1: boom"))])),
    );
    script["history"] = json!({ S2: {"items": []}, S3: {"items": []} });
    fx.write_script(script);
    let crashed = fx.create(&sessions, "two").await;
    let mut sub = subscribe(&sessions).await;
    let _ = until_ended(&mut sub, &crashed).await;
    sessions.shutdown(None).await;
    drop(sessions);

    let sessions = fx.open();
    let (views, _) = sessions.list().await.unwrap();
    assert_eq!(views.len(), 2);
    for view in &views {
        assert_eq!(view.state, SessionState::Ended);
        assert_eq!(view.exit_reason, None);
        assert!(view.resumable.ok);
    }
    for view in &views {
        let resumed = sessions.resume(&view.id, None).await.unwrap();
        assert_eq!(resumed.state, SessionState::Running);
    }
}

fn check_state_keys(events: &[Value]) {
    for e in events.iter().filter(|e| e["type"] == "session.state") {
        let mut keys: Vec<&str> = e["data"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            [
                "background",
                "effort",
                "efforts",
                "mode",
                "model",
                "models",
                "modes",
                "state",
                "turnRunning"
            ],
            "{e}"
        );
    }
}

async fn until_turn_over(sub: &mut Subscription) -> Vec<Value> {
    until(sub, "session.state", |e| e["data"]["turnRunning"] == false).await
}

#[tokio::test]
async fn turn_running_goes_out_as_session_state() {
    let fx = Fixture::new();
    fx.write_script(live(json!({}), on_prompt(json!([delay(500), turn_done()]))));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    let mut events = until_kind(&mut sub, "session.state").await;
    assert_eq!(events.last().unwrap()["data"]["turnRunning"], false);
    events.extend(until_turn_over(&mut sub).await);
    let events = without_patches(events);
    assert_eq!(
        kinds(&events),
        [
            "session.added",
            "session.state",
            "session.prompt_queued",
            "session.user_message",
            "session.state",
            "session.turn_started",
            "session.turn_ended",
            "session.state"
        ]
    );
    assert!(events.iter().all(|e| e["session"] == id.as_str()));
    assert_eq!(events[4]["data"]["turnRunning"], true);
    assert_eq!(events[4]["data"]["state"], "running");
    assert_eq!(events[7]["data"]["state"], "running");
    assert_eq!(
        events[7]["data"],
        json!({"state": "running", "turnRunning": false, "background": [], "models": models(),
               "modes": modes(), "model": "default", "mode": "default",
               "efforts": efforts(), "effort": "low"})
    );
    check_state_keys(&events);
}

#[tokio::test]
async fn turn_running_ends_on_interrupt_and_error() {
    let fx = Fixture::new();
    fx.write_script(live(json!({}), on_prompt(json!([delay(100_000_000)]))));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    until_kind(&mut sub, "session.turn_started").await;
    assert!(sessions.list().await.unwrap().0[0].turn_running);
    assert_eq!(sessions.interrupt(&id).await, Ok(()));
    let events = until_turn_over(&mut sub).await;
    let n = events.len();
    assert!(n >= 2, "{events:?}");
    assert_eq!(events[n - 2]["type"], "session.turn_ended");
    assert_eq!(events[n - 2]["data"], json!({"reason": "interrupted"}));
    assert!(
        events[..n - 2].iter().all(|e| e["type"] != "session.state"),
        "{events:?}"
    );
    check_state_keys(&events);
    assert!(!sessions.list().await.unwrap().0[0].turn_running);

    let fx = Fixture::new();
    fx.write_script(live(
        json!({}),
        on_prompt(json!([ev(
            "turn_ended",
            json!({"reason": "error", "message": "boom"})
        )])),
    ));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    fx.create(&sessions, "go").await;
    until_kind(&mut sub, "session.turn_started").await;
    let events = without_patches(until_turn_over(&mut sub).await);
    assert_eq!(
        kinds(&events),
        ["session.turn_ended", "session.state"],
        "{events:?}"
    );
    assert_eq!(events[0]["data"]["reason"], "error");
    check_state_keys(&events);
    assert!(!sessions.list().await.unwrap().0[0].turn_running);
}

#[tokio::test]
async fn list_shows_turn_running() {
    let fx = Fixture::new();
    fx.write_script(live(
        json!({}),
        on_prompt(json!([delay(500), request("q1"), delay(500), turn_done()])),
    ));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    let shown = |views: Vec<crate::sessions::SessionView>| {
        let view = views.into_iter().find(|v| v.id == id).unwrap();
        (view.state, view.turn_running)
    };
    until(&mut sub, "session.state", |e| {
        e["data"]["turnRunning"] == true
    })
    .await;
    assert_eq!(
        shown(sessions.list().await.unwrap().0),
        (SessionState::Running, true)
    );
    until(&mut sub, "session.state", |e| {
        e["data"]["state"] == "waiting"
    })
    .await;
    assert_eq!(
        shown(sessions.list().await.unwrap().0),
        (SessionState::Waiting, true)
    );
    until_kind(&mut sub, "session.updated").await;
    assert_eq!(
        shown(sessions.list().await.unwrap().0),
        (SessionState::Running, false)
    );
    let json = serde_json::to_value(&sessions.list().await.unwrap().0[0]).unwrap();
    assert_eq!(json["turnRunning"], false);
}

#[tokio::test]
async fn turn_running_is_told_once_per_change() {
    let fx = Fixture::new();
    fx.write_script(live(
        json!({}),
        on_prompt(json!([
            ev("turn_started", json!({})),
            delay(200),
            turn_done()
        ])),
    ));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    fx.create(&sessions, "go").await;
    let events = until_kind(&mut sub, "session.updated").await;
    let told: Vec<&Value> = events
        .iter()
        .filter(|e| e["type"] == "session.state")
        .map(|e| &e["data"]["turnRunning"])
        .collect();
    assert_eq!(told, [&json!(false), &json!(true), &json!(false)]);
    assert_eq!(
        events
            .iter()
            .filter(|e| e["type"] == "session.turn_started")
            .count(),
        2
    );
}

#[tokio::test]
async fn ended_is_not_turn_running() {
    let fx = Fixture::new();
    fx.write_script(live(json!({}), on_prompt(json!([delay(100_000_000)]))));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    until_kind(&mut sub, "session.turn_started").await;
    sessions.end(&id).await.unwrap();
    let events = until_ended(&mut sub, &id).await;
    let ended = events.last().unwrap();
    assert_eq!(ended["data"]["turnRunning"], false);
    let (views, _) = sessions.list().await.unwrap();
    assert_eq!(views[0].state, SessionState::Ended);
    assert!(!views[0].turn_running);

    fx.write_script(live(
        json!({"agentSessionId": S3}),
        on_prompt(json!([delay(200), exited(json!("exit code 1: boom"))])),
    ));
    let other = fx.create(&sessions, "go").await;
    until(&mut sub, "session.state", |e| {
        e["session"] == other.as_str() && e["data"]["turnRunning"] == true
    })
    .await;
    let events = until_ended(&mut sub, &other).await;
    assert_eq!(events.last().unwrap()["data"]["turnRunning"], false);
    assert!(
        events
            .iter()
            .all(|e| !(e["type"] == "session.state" && e["data"]["turnRunning"] == false)),
        "{events:?}"
    );
    let (views, _) = sessions.list().await.unwrap();
    let view = views.iter().find(|v| v.id == other).unwrap();
    assert_eq!(view.state, SessionState::Ended);
    assert!(!view.turn_running);
}

async fn end_now(sessions: &Sessions, id: &str) {
    let mut sub = subscribe(sessions).await;
    sessions.end(id).await.unwrap();
    until_ended(&mut sub, id).await;
}

#[tokio::test]
async fn thinking_is_forwarded_and_kept_live() {
    let fx = Fixture::new();
    let steps = json!([
        ev("thinking", json!({"messageId": "m1", "delta": "Let me "})),
        ev("thinking", json!({"messageId": "m2", "delta": "check."})),
        ev("text", json!({"messageId": "m2", "delta": "Done."})),
        turn_done(),
    ]);
    let mut script = live(json!({}), on_prompt(steps));
    script["history"] = json!({ AS: {"items": [
        {"type": "user", "text": "Fix"},
        {"type": "assistant", "text": "Done.", "messageId": "m2"}
    ]} });
    fx.write_script(script);
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "Fix").await;
    let events = without_patches(until_kind(&mut sub, "session.turn_ended").await);
    let thinking: Vec<&Value> = events
        .iter()
        .filter(|e| e["type"] == "session.thinking")
        .collect();
    assert_eq!(thinking.len(), 2, "{events:?}");
    assert_eq!(
        thinking[0]["data"],
        json!({"messageId": "m1", "delta": "Let me "})
    );
    assert_eq!(
        thinking[1]["data"],
        json!({"messageId": "m2", "delta": "check."})
    );
    assert!(thinking.iter().all(|e| e["session"] == id.as_str()));

    let view = sessions.items(&id).await.unwrap();
    assert_eq!(
        view.items,
        vec![
            Item::User {
                text: "Fix".into(),
                sent: true,
                mid_turn: false,
                pictures: Vec::new(),
                mail: None,
                notes: Vec::new(),
            },
            Item::Thinking {
                text: "Let me \n\ncheck.".into(),
                message_id: Some("m2".into())
            },
            Item::Assistant {
                text: "Done.".into(),
                message_id: Some("m2".into())
            },
        ]
    );

    end_now(&sessions, &id).await;
    let view = sessions.items(&id).await.unwrap();
    assert!(!view.items.is_empty(), "{:?}", view.items);
    assert!(
        view.items
            .iter()
            .all(|item| !matches!(item, Item::Thinking { .. })),
        "{:?}",
        view.items
    );
}

fn usage(used: u64, size: u64) -> Value {
    ev("usage", json!({"used": used, "size": size}))
}

fn usage_script() -> Value {
    live(
        json!({}),
        json!({"prompts": [
            {"match": "one", "steps": [usage(46210, 200000), turn_done()]},
            {"match": "two", "steps": [usage(0, 200000), turn_done()]},
        ]}),
    )
}

#[tokio::test]
async fn usage_is_kept_and_forwarded() {
    let fx = Fixture::new();
    fx.write_script(usage_script());
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "Fix").await;
    until_kind(&mut sub, "session.turn_ended").await;
    let view = sessions.items(&id).await.unwrap();
    assert_eq!(view.usage, None);
    assert_eq!(serde_json::to_value(&view).unwrap()["usage"], Value::Null);

    sessions.prompt(&id, "one", &[]).await.unwrap();
    let events = until_kind(&mut sub, "session.usage").await;
    let forwarded = events.last().unwrap();
    assert_eq!(forwarded["session"], id.as_str());
    assert_eq!(forwarded["data"], json!({"used": 46210, "size": 200000}));
    let view = sessions.items(&id).await.unwrap();
    assert_eq!(
        serde_json::to_value(&view).unwrap()["usage"],
        json!({"used": 46210, "size": 200000})
    );
    until_kind(&mut sub, "session.turn_ended").await;

    sessions.prompt(&id, "two", &[]).await.unwrap();
    until_kind(&mut sub, "session.usage").await;
    let view = sessions.items(&id).await.unwrap();
    assert_eq!(
        serde_json::to_value(&view).unwrap()["usage"],
        json!({"used": 0, "size": 200000})
    );
    until_kind(&mut sub, "session.turn_ended").await;

    sessions.set_model(&id, "fast").await.unwrap();
    until_kind(&mut sub, "session.model_changed").await;
    let view = sessions.items(&id).await.unwrap();
    assert_eq!(view.model.as_deref(), Some("fast"));
    assert_eq!(
        serde_json::to_value(&view).unwrap()["usage"],
        json!({"used": 0, "size": 200000})
    );
}

#[tokio::test]
async fn quota_is_not_forwarded() {
    let fx = Fixture::new();
    let quota = ev(
        "quota",
        json!({"windows": [
            {"id": "5h", "label": "5h", "usedBp": 1500, "resetsAt": 1796979600},
            {"id": "7d", "label": "7d", "usedBp": 8600, "resetsAt": null},
        ]}),
    );
    fx.write_script(live(
        json!({}),
        json!({"prompts": [
            {"match": "one", "steps": [quota, usage(46210, 200000), turn_done()]},
        ]}),
    ));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "Fix").await;
    until_kind(&mut sub, "session.turn_ended").await;

    sessions.prompt(&id, "one", &[]).await.unwrap();
    let events = until_kind(&mut sub, "session.turn_ended").await;
    let kinds = kinds(&events);
    assert!(!kinds.contains(&"session.quota"), "{kinds:?}");
    assert!(kinds.contains(&"session.usage"), "{kinds:?}");
}

#[tokio::test]
async fn usage_is_null_once_ended() {
    let fx = Fixture::new();
    let mut script = usage_script();
    script["history"] = json!({
        AS: {"items": history_items()},
        S1: {"items": history_items()},
    });
    fx.write_script(script);
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "one").await;
    until_kind(&mut sub, "session.usage").await;
    until_kind(&mut sub, "session.turn_ended").await;
    assert!(sessions.items(&id).await.unwrap().usage.is_some());
    assert_eq!(sessions.end(&id).await, Ok(()));
    until_ended(&mut sub, &id).await;
    let view = sessions.items(&id).await.unwrap();
    assert_eq!(view.session.state, SessionState::Ended);
    assert!(!view.unavailable);
    assert_eq!(view.usage, None);
    assert_eq!(serde_json::to_value(&view).unwrap()["usage"], Value::Null);

    fx.add_row("01A", &fx.ok, S1, "old", START);
    let view = sessions.items("01A").await.unwrap();
    assert!(!view.unavailable);
    assert_eq!(view.usage, None);
    assert_eq!(serde_json::to_value(&view).unwrap()["usage"], Value::Null);
}

pub(crate) fn bg_item(id: &str, started_at: i64) -> Value {
    json!({
        "id": id,
        "kind": "shell",
        "description": format!("Run {id}"),
        "startedAt": started_at,
        "stoppable": false
    })
}

pub(crate) fn background(items: Value) -> Value {
    ev("background", json!({ "items": items }))
}

fn backgrounds(events: &[Value]) -> Vec<(Value, Value)> {
    events
        .iter()
        .filter(|e| e["type"] == "session.state")
        .map(|e| {
            (
                e["data"]["turnRunning"].clone(),
                e["data"]["background"].clone(),
            )
        })
        .collect()
}

#[tokio::test]
async fn background_goes_out_as_session_state() {
    let (a, b) = (bg_item("a", 1), bg_item("b", 2));
    let fx = Fixture::new();
    let mut script = live(json!({}), json!({}));
    script["live"]["prompts"] = json!([
        {"match": "go", "steps": [
            background(json!([a])),
            background(json!([a])),
            background(json!([a, b])),
            background(json!([])),
            turn_done()
        ]},
        {"match": "two", "steps": [background(json!([b, a])), delay(100_000_000)]}
    ]);
    fx.write_script(script);
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    let mut events = until_kind(&mut sub, "session.state").await;
    assert_eq!(events.last().unwrap()["data"]["background"], json!([]));
    events.extend(until_turn_over(&mut sub).await);
    assert_eq!(
        backgrounds(&events),
        [
            (json!(false), json!([])),
            (json!(true), json!([])),
            (json!(true), json!([a])),
            (json!(true), json!([a, b])),
            (json!(true), json!([])),
            (json!(false), json!([])),
        ]
    );
    assert!(
        events.iter().all(|e| e["type"] != "session.background"),
        "{events:?}"
    );
    assert!(events.iter().all(|e| e["session"] == id.as_str()));
    check_state_keys(&events);

    sessions.prompt(&id, "two", &[]).await.unwrap();
    let events = until(&mut sub, "session.state", |e| {
        e["data"]["background"]
            .as_array()
            .is_some_and(|b| b.len() == 2)
    })
    .await;
    assert_eq!(events.last().unwrap()["data"]["background"], json!([b, a]));
    assert!(
        events.iter().all(|e| e["type"] != "session.background"),
        "{events:?}"
    );
    check_state_keys(&events);
    let (views, _) = sessions.list().await.unwrap();
    assert_eq!(
        serde_json::to_value(&views[0].background).unwrap(),
        json!([b, a])
    );
}

#[tokio::test]
async fn background_keeps_stoppable() {
    let a = json!({"id": "a", "kind": "shell", "description": "Run a", "startedAt": 1,
                   "stoppable": true});
    let b = json!({"id": "b", "kind": "scheduled", "description": "Run b", "startedAt": null,
                   "stoppable": false});
    let fx = Fixture::new();
    fx.write_script(live(
        json!({}),
        on_prompt(json!([background(json!([a, b])), delay(100_000_000)])),
    ));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    fx.create(&sessions, "go").await;
    let events = until(&mut sub, "session.state", |e| {
        e["data"]["background"]
            .as_array()
            .is_some_and(|b| b.len() == 2)
    })
    .await;
    let sent = &events.last().unwrap()["data"]["background"];
    assert_eq!(sent, &json!([a, b]));
    assert_eq!(sent[0]["stoppable"], json!(true));
    assert_eq!(sent[1]["stoppable"], json!(false));
    let (views, _) = sessions.list().await.unwrap();
    let listed = &views[0].background;
    assert_eq!(serde_json::to_value(listed).unwrap(), json!([a, b]));
    assert!(listed[0].stoppable);
    assert!(!listed[1].stoppable);
}

#[tokio::test]
async fn background_is_empty_after_a_restart() {
    let a = bg_item("a", 1);
    let fx = Fixture::new();
    fx.write_script(live(
        json!({}),
        on_prompt(json!([background(json!([a])), delay(100_000_000)])),
    ));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    until(&mut sub, "session.state", |e| {
        e["data"]["background"] == json!([a])
    })
    .await;
    assert_eq!(
        serde_json::to_value(&sessions.list().await.unwrap().0[0].background).unwrap(),
        json!([a])
    );
    sessions.shutdown(None).await;
    drop(sessions);

    let sessions = fx.open();
    let (views, _) = sessions.list().await.unwrap();
    assert_eq!(views.len(), 1);
    assert_eq!(views[0].id, id);
    assert_eq!(views[0].state, SessionState::Ended);
    assert!(views[0].background.is_empty());
}

#[tokio::test]
async fn background_ends_with_the_session() {
    let a = bg_item("a", 1);
    let check = |events: &[Value]| {
        assert_eq!(events.last().unwrap()["data"]["background"], json!([]));
        assert!(
            events
                .iter()
                .all(|e| !(e["type"] == "session.state" && e["data"]["background"] == json!([]))),
            "{events:?}"
        );
    };

    let fx = Fixture::new();
    fx.write_script(live(
        json!({}),
        on_prompt(json!([
            background(json!([a])),
            delay(200),
            exited(json!(null))
        ])),
    ));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    until(&mut sub, "session.state", |e| {
        e["data"]["background"] == json!([a])
    })
    .await;
    check(&until_ended(&mut sub, &id).await);
    let (views, _) = sessions.list().await.unwrap();
    let view = views.iter().find(|v| v.id == id).unwrap();
    assert_eq!(view.state, SessionState::Ended);
    assert!(view.background.is_empty());

    fx.write_script(live(
        json!({"agentSessionId": S3}),
        on_prompt(json!([background(json!([a])), delay(100_000_000)])),
    ));
    let other = fx.create(&sessions, "go").await;
    until(&mut sub, "session.state", |e| {
        e["session"] == other.as_str() && e["data"]["background"] == json!([a])
    })
    .await;
    sessions.end(&other).await.unwrap();
    check(&until_ended(&mut sub, &other).await);
    let (views, _) = sessions.list().await.unwrap();
    let view = views.iter().find(|v| v.id == other).unwrap();
    assert_eq!(view.state, SessionState::Ended);
    assert!(view.background.is_empty());
}

#[tokio::test]
async fn reply_arrived_leaves_the_turn_and_the_queue() {
    let fx = Fixture::new();
    let mut script = live(json!({}), json!({}));
    script["live"]["prompts"] = json!([
        {"match": "go", "steps": [ev("reply_arrived", json!({})), delay(1000), turn_done()]}
    ]);
    fx.write_script(script);
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    let mut events = until(&mut sub, "session.patch", |e| {
        e["data"]["attention"] == "done"
    })
    .await;
    sessions.prompt(&id, "later", &[]).await.unwrap();
    sessions.command(&id, compact(None)).await.unwrap();
    let during = until_kind(&mut sub, "session.turn_ended").await;
    assert_eq!(
        data_of(&during, "session.user_message"),
        [&json!({"queueId": "p2", "text": "later", "midTurn": true})]
    );
    events.extend(during);
    let started = events
        .iter()
        .position(|e| e["type"] == "session.state" && e["data"]["turnRunning"] == true)
        .unwrap();
    assert!(
        events[started..]
            .iter()
            .all(|e| !(e["type"] == "session.state" && e["data"]["turnRunning"] == false)),
        "{events:?}"
    );
    assert!(
        events.iter().all(|e| e["type"] != "session.reply_arrived"),
        "{events:?}"
    );
    assert_eq!(prompts_sent(&fx), ["go"]);

    let after = until_kind(&mut sub, "session.user_message").await;
    assert_eq!(after.last().unwrap()["data"]["text"], "/compact");
    assert_eq!(commands_run(&fx).len(), 1);
}

#[tokio::test]
async fn a_turn_the_agent_starts_takes_queue_and_stop() {
    let fx = Fixture::new();
    fx.write_script(live(
        json!({}),
        on_prompt(json!([
            ev("turn_ended", json!({"reason": "interrupted"})),
            ev("turn_started", json!({})),
            delay(100_000_000)
        ])),
    ));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    let mut events = until_kind(&mut sub, "session.turn_started").await;
    events.extend(until_kind(&mut sub, "session.turn_started").await);
    events.extend(
        until(&mut sub, "session.state", |e| {
            e["data"]["turnRunning"] == true
        })
        .await,
    );
    assert_eq!(
        count_calls(&fx, |c| matches!(c, ScriptCall::Prompt { .. })),
        1
    );

    sessions.prompt(&id, "later", &[]).await.unwrap();
    let queued = until_kind(&mut sub, "session.prompt_queued").await;
    assert!(
        queued.iter().all(|e| e["type"] != "session.user_message"),
        "{queued:?}"
    );
    events.extend(queued);
    assert_eq!(
        count_calls(&fx, |c| matches!(c, ScriptCall::Prompt { .. })),
        1
    );

    assert_eq!(sessions.interrupt(&id).await, Ok(()));
    assert_eq!(
        count_calls(&fx, |c| matches!(c, ScriptCall::Interrupt { .. })),
        1
    );
    let stopped = until_kind(&mut sub, "session.turn_ended").await;
    assert!(
        stopped
            .iter()
            .any(|e| e["type"] == "session.prompt_dropped"),
        "{stopped:?}"
    );
    assert_eq!(
        stopped.last().unwrap()["data"],
        json!({"reason": "interrupted"})
    );
    events.extend(stopped);
    events.extend(until_kind(&mut sub, "session.updated").await);
    events.extend(ready_now(&mut sub).await);
    assert!(
        events
            .iter()
            .all(|e| !(e["type"] == "session.patch" && e["data"].get("attention").is_some())),
        "{events:?}"
    );
    let (views, _) = sessions.list().await.unwrap();
    assert_eq!(views[0].attention, None);
    assert_eq!(prompts_sent(&fx), ["go"]);
}

fn compact(instruction: Option<&str>) -> HubCommand {
    HubCommand::Compact {
        instruction: instruction.map(Into::into),
    }
}

fn commands_run(fx: &Fixture) -> Vec<(String, Option<String>)> {
    fx.driver
        .calls()
        .into_iter()
        .filter_map(|c| match c {
            ScriptCall::Command { name, args, .. } => Some((name, args)),
            _ => None,
        })
        .collect()
}

fn sent_in_order(fx: &Fixture) -> Vec<String> {
    fx.driver
        .calls()
        .into_iter()
        .filter_map(|c| match c {
            ScriptCall::Prompt { text, .. } => Some(format!("prompt {text}")),
            ScriptCall::AddPrompt { text, .. } => Some(format!("add {text}")),
            ScriptCall::Command { name, args, .. } => Some(match args {
                Some(args) => format!("command /{name} {args}"),
                None => format!("command /{name}"),
            }),
            _ => None,
        })
        .collect()
}

fn without_state(events: Vec<Value>) -> Vec<Value> {
    events
        .into_iter()
        .filter(|e| {
            !["session.state", "session.patch", "session.updated"]
                .contains(&e["type"].as_str().unwrap())
        })
        .collect()
}

fn items_json(view: &crate::sessions::ItemsView) -> Vec<Value> {
    view.items
        .iter()
        .map(|i| serde_json::to_value(i).unwrap())
        .collect()
}

fn listed(views: Vec<crate::sessions::SessionView>, id: &str) -> crate::sessions::SessionView {
    views.into_iter().find(|v| v.id == id).unwrap()
}

#[tokio::test(start_paused = true)]
async fn commands_run_like_prompts() {
    let fx = Fixture::new();
    fx.write_script(live(
        json!({}),
        json!({"prompts": [
            {"match": "slow", "steps": [delay(1000), turn_done()]},
            {"steps": [turn_done()]},
        ]}),
    ));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    until_kind(&mut sub, "session.turn_ended").await;

    assert_eq!(
        sessions.command(&id, compact(Some("keep x"))).await,
        Ok("p2".to_string())
    );
    let events = without_state(until_kind(&mut sub, "session.turn_ended").await);
    assert_eq!(
        kinds(&events),
        [
            "session.prompt_queued",
            "session.user_message",
            "session.turn_started",
            "session.compact_started",
            "session.compact_ended",
            "session.turn_ended",
        ]
    );
    assert_eq!(
        events[0]["data"],
        json!({"queueId": "p2", "text": "/compact keep x", "command": {"name": "compact"}})
    );
    assert_eq!(
        events[1]["data"],
        json!({"queueId": "p2", "text": "/compact keep x"})
    );
    assert_eq!(events[3]["data"], json!({"trigger": "manual"}));
    assert_eq!(events[4]["data"], json!({"ok": true}));
    assert_eq!(events[5]["data"], json!({"reason": "done"}));
    assert_eq!(
        commands_run(&fx),
        [("compact".to_string(), Some("keep x".to_string()))]
    );
    assert!(fx.driver.calls().contains(&ScriptCall::Command {
        agent_session_id: AS.into(),
        name: "compact".into(),
        args: Some("keep x".into()),
    }));
    let view = sessions.items(&id).await.unwrap();
    let items = items_json(&view);
    assert_eq!(
        items[items.len() - 2..],
        [
            json!({"type": "user", "text": "/compact keep x"}),
            json!({"type": "compaction", "trigger": "manual"}),
        ]
    );

    let fx = Fixture::new();
    fx.write_script(live(
        json!({}),
        json!({"prompts": [
            {"match": "slow", "steps": [delay(1000), turn_done()]},
            {"steps": [turn_done()]},
        ]}),
    ));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "slow").await;
    until_kind(&mut sub, "session.turn_started").await;
    assert_eq!(
        sessions.prompt(&id, "before", &[]).await,
        Ok("p2".to_string())
    );
    assert_eq!(
        sessions.command(&id, compact(None)).await,
        Ok("p3".to_string())
    );
    let now = ready_now(&mut sub).await;
    assert_eq!(
        kinds(&now),
        ["session.prompt_queued", "session.prompt_queued"]
    );
    assert_eq!(
        now[1]["data"],
        json!({"queueId": "p3", "text": "/compact", "command": {"name": "compact"}})
    );
    assert_eq!(
        sessions.prompt(&id, "after", &[]).await,
        Ok("p4".to_string())
    );
    let view = sessions.items(&id).await.unwrap();
    assert_eq!(
        serde_json::to_value(&view.queued).unwrap(),
        json!([
            {"queueId": "p2", "text": "before"},
            {"queueId": "p3", "text": "/compact", "command": {"name": "compact"}},
            {"queueId": "p4", "text": "after"},
        ])
    );
    assert!(commands_run(&fx).is_empty(), "not before the turn ended");

    let events = until(&mut sub, "session.user_message", |e| {
        e["data"]["queueId"] == "p3"
    })
    .await;
    let sent: Vec<&Value> = events
        .iter()
        .filter(|e| e["type"] == "session.user_message")
        .map(|e| &e["data"])
        .collect();
    assert_eq!(
        sent,
        [
            &json!({"queueId": "p2", "text": "before", "midTurn": true}),
            &json!({"queueId": "p4", "text": "after", "midTurn": true}),
            &json!({"queueId": "p3", "text": "/compact"}),
        ]
    );
    assert_eq!(
        sent_in_order(&fx),
        ["prompt slow", "add before", "add after", "command /compact"]
    );
    assert_eq!(commands_run(&fx), [("compact".to_string(), None)]);
}

#[tokio::test(start_paused = true)]
async fn one_compaction_at_a_time() {
    let fx = Fixture::new();
    fx.write_script(live(
        json!({}),
        json!({
            "prompts": [
                {"match": "slow", "steps": [delay(1000), turn_done()]},
                {"steps": [turn_done()]},
            ],
            "commands": [{"steps": [delay(1000), ev("compact_ended", json!({"ok": true})), turn_done()]}],
        }),
    ));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    until_kind(&mut sub, "session.turn_ended").await;
    let pending = Err(SessionError::CommandPending("compaction"));

    assert_eq!(
        sessions.command(&id, compact(None)).await,
        Ok("p2".to_string())
    );
    until_kind(&mut sub, "session.compact_started").await;
    assert_eq!(sessions.command(&id, compact(Some("again"))).await, pending);
    assert!(ready_now(&mut sub).await.is_empty(), "nothing goes out");
    assert_eq!(sessions.prompt(&id, "hi", &[]).await, Ok("p3".to_string()));
    assert_eq!(sessions.command(&id, compact(None)).await, pending);
    until(&mut sub, "session.user_message", |e| {
        e["data"]["queueId"] == "p3"
    })
    .await;
    until_kind(&mut sub, "session.turn_ended").await;
    assert_eq!(
        sessions.command(&id, compact(None)).await,
        Ok("p4".to_string())
    );
    until_kind(&mut sub, "session.turn_ended").await;

    assert_eq!(
        sessions.prompt(&id, "slow", &[]).await,
        Ok("p5".to_string())
    );
    assert_eq!(
        sessions.command(&id, compact(None)).await,
        Ok("p6".to_string())
    );
    until(&mut sub, "session.prompt_queued", |e| {
        e["data"]["queueId"] == "p6"
    })
    .await;
    assert_eq!(sessions.command(&id, compact(None)).await, pending);
    assert!(ready_now(&mut sub).await.is_empty(), "nothing goes out");
    let view = sessions.items(&id).await.unwrap();
    assert_eq!(view.queued.len(), 1);
    until(&mut sub, "session.user_message", |e| {
        e["data"]["queueId"] == "p6"
    })
    .await;
    until_kind(&mut sub, "session.turn_ended").await;
    assert_eq!(
        sessions.command(&id, compact(None)).await,
        Ok("p7".to_string())
    );
    assert_eq!(commands_run(&fx).len(), 4);
}

#[tokio::test(start_paused = true)]
async fn an_automatic_compaction_does_not_count() {
    let fx = Fixture::new();
    fx.write_script(live(
        json!({}),
        on_prompt(json!([
            ev("compact_started", json!({"trigger": "auto"})),
            delay(1000),
            ev("compact_ended", json!({"ok": true})),
            turn_done(),
        ])),
    ));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    let events = until_kind(&mut sub, "session.compact_started").await;
    assert_eq!(events.last().unwrap()["data"], json!({"trigger": "auto"}));
    assert_eq!(
        sessions.command(&id, compact(None)).await,
        Ok("p2".to_string())
    );
    assert_eq!(sessions.items(&id).await.unwrap().queued.len(), 1);
    let events = until(&mut sub, "session.compact_started", |e| {
        e["data"]["trigger"] == "manual"
    })
    .await;
    assert_eq!(
        kinds(&without_state(events)),
        [
            "session.prompt_queued",
            "session.compact_ended",
            "session.turn_ended",
            "session.user_message",
            "session.turn_started",
            "session.compact_started",
        ]
    );
    until_kind(&mut sub, "session.turn_ended").await;
    assert_eq!(
        count_calls(&fx, |c| matches!(c, ScriptCall::Command { .. })),
        1
    );
}

#[tokio::test(start_paused = true)]
async fn commands_do_not_title_a_session() {
    let fx = Fixture::new();
    fx.write_script(live(json!({}), json!({})));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "").await;
    sessions.command(&id, compact(None)).await.unwrap();
    until_kind(&mut sub, "session.turn_ended").await;
    until_kind(&mut sub, "session.updated").await;
    assert_eq!(listed(sessions.list().await.unwrap().0, &id).title, "");
    sessions.prompt(&id, "hello", &[]).await.unwrap();
    assert_eq!(listed(sessions.list().await.unwrap().0, &id).title, "hello");
}

#[tokio::test(start_paused = true)]
async fn commands_count_as_sent() {
    let fx = Fixture::new();
    fx.write_script(live(
        json!({}),
        json!({"prompts": [
            {"match": "slow", "steps": [delay(1000), turn_done()]},
            {"steps": [turn_done()]},
        ]}),
    ));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "").await;
    let last_sent = |views: Vec<crate::sessions::SessionView>| listed(views, &id).last_sent_at;
    assert_eq!(last_sent(sessions.list().await.unwrap().0), None);
    fx.clock.advance(60);
    sessions.command(&id, compact(None)).await.unwrap();
    assert_eq!(
        last_sent(sessions.list().await.unwrap().0),
        Some(START + 60)
    );
    until_kind(&mut sub, "session.turn_ended").await;

    fx.clock.advance(60);
    sessions.prompt(&id, "slow", &[]).await.unwrap();
    fx.clock.advance(60);
    assert_eq!(
        sessions.command(&id, compact(None)).await,
        Ok("p3".to_string())
    );
    assert_eq!(
        last_sent(sessions.list().await.unwrap().0),
        Some(START + 120)
    );
    until(&mut sub, "session.user_message", |e| {
        e["data"]["queueId"] == "p3"
    })
    .await;
    until(&mut sub, "session.patch", |e| {
        e["data"]["lastSentAt"] == START + 180
    })
    .await;
    assert_eq!(
        last_sent(sessions.list().await.unwrap().0),
        Some(START + 180)
    );
}

#[tokio::test]
async fn dropped_commands_leave_no_not_sent() {
    let fx = Fixture::new();
    let rules = json!({"prompts": [
        {"match": "quick", "steps": [turn_done()]},
        {"steps": [delay(100_000_000)]},
    ]});
    fx.write_script(live(json!({}), rules));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "quick").await;
    until_kind(&mut sub, "session.turn_ended").await;

    sessions.prompt(&id, "long", &[]).await.unwrap();
    assert_eq!(
        sessions.prompt(&id, "three", &[]).await,
        Ok("p3".to_string())
    );
    assert_eq!(
        sessions.command(&id, compact(None)).await,
        Ok("p4".to_string())
    );
    until(&mut sub, "session.prompt_queued", |e| {
        e["data"]["queueId"] == "p4"
    })
    .await;
    assert_eq!(sessions.interrupt(&id).await, Ok(()));
    let events = until_kind(&mut sub, "session.turn_ended").await;
    let dropped: Vec<&Value> = events
        .iter()
        .filter(|e| e["type"] == "session.prompt_dropped")
        .map(|e| &e["data"])
        .collect();
    assert_eq!(
        dropped,
        [&json!({"queueId": "p4"}), &json!({"queueId": "p3"})]
    );
    let view = sessions.items(&id).await.unwrap();
    assert!(view.queued.is_empty());
    assert!(view.items.contains(&Item::User {
        text: "three".into(),
        sent: false,
        mid_turn: false,
        pictures: Vec::new(),
        mail: None,
        notes: Vec::new(),
    }));
    assert!(
        view.items
            .iter()
            .all(|i| !matches!(i, Item::User { text, .. } if text.starts_with("/compact"))),
        "{:?}",
        view.items
    );
    assert!(commands_run(&fx).is_empty());
}

#[tokio::test(start_paused = true)]
async fn commands_are_dropped_when_the_agent_ends() {
    let fx = Fixture::new();
    fx.write_script(live(
        json!({}),
        on_prompt(json!([delay(1000), exited(json!("boom"))])),
    ));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    until_kind(&mut sub, "session.turn_started").await;
    assert_eq!(
        sessions.command(&id, compact(None)).await,
        Ok("p2".to_string())
    );
    let events = without_patches(until_ended(&mut sub, &id).await);
    let tail: Vec<&Value> = events
        .iter()
        .filter(|e| e["type"] != "session.state")
        .collect();
    assert_eq!(tail.len(), 3, "{events:?}");
    assert_eq!(tail[0]["type"], "session.prompt_queued");
    assert_eq!(tail[1]["type"], "session.prompt_dropped");
    assert_eq!(tail[1]["data"], json!({"queueId": "p2"}));
    assert_eq!(tail[2]["type"], "session.updated");
    assert_eq!(tail[2]["data"]["state"], "ended");
    assert!(commands_run(&fx).is_empty());
}

#[tokio::test(start_paused = true)]
async fn refused_commands_are_dropped() {
    let fx = Fixture::new();
    fx.write_script(live(
        json!({}),
        json!({"commands": [{"error": {"kind": "rejected", "message": "no"}}]}),
    ));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    until_kind(&mut sub, "session.turn_ended").await;
    until_kind(&mut sub, "session.updated").await;
    let refused = Err(SessionError::AgentRejected("no".into()));
    assert_eq!(sessions.command(&id, compact(None)).await, refused);
    let now = without_patches(ready_now(&mut sub).await);
    assert_eq!(
        kinds(&now),
        ["session.prompt_queued", "session.prompt_dropped"]
    );
    assert_eq!(now[1]["data"], json!({"queueId": "p2"}));
    let view = sessions.items(&id).await.unwrap();
    assert!(view.queued.is_empty());
    assert!(!view.turn_running);
    assert!(
        view.items
            .iter()
            .all(|i| !matches!(i, Item::User { text, .. } if text.starts_with("/compact"))),
        "{:?}",
        view.items
    );
    assert_eq!(sessions.command(&id, compact(None)).await, refused);
}

#[tokio::test]
async fn a_command_is_a_turn() {
    let fx = Fixture::new();
    fx.write_script(live(
        json!({"agentSessionId": null}),
        json!({"commands": [
            {"match": "fail", "steps": [
                ev("compact_ended", json!({"ok": false})),
                ev("turn_ended", json!({"reason": "error", "message": "Error: No messages to compact"})),
            ]},
            {"match": "stop", "steps": [delay(100_000_000)]},
        ]}),
    ));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let attention =
        |views: Vec<crate::sessions::SessionView>, id: &str| listed(views, id).attention;

    let id = fx.create(&sessions, "").await;
    until_kind(&mut sub, "session.state").await;
    sessions.command(&id, compact(None)).await.unwrap();
    let events = without_patches(until_turn_over(&mut sub).await);
    assert_eq!(
        kinds(&events),
        [
            "session.prompt_queued",
            "session.user_message",
            "session.state",
            "session.turn_started",
            "session.compact_started",
            "session.compact_ended",
            "session.turn_ended",
            "session.state",
        ]
    );
    assert_eq!(events[2]["data"]["turnRunning"], true);
    assert!(!sessions.items(&id).await.unwrap().turn_running);
    assert_eq!(
        attention(sessions.list().await.unwrap().0, &id),
        Some(Attention::Done)
    );

    let id = fx.create(&sessions, "").await;
    until_kind(&mut sub, "session.state").await;
    sessions.command(&id, compact(Some("fail"))).await.unwrap();
    until_turn_over(&mut sub).await;
    assert_eq!(
        attention(sessions.list().await.unwrap().0, &id),
        Some(Attention::Failed)
    );
    let items = items_json(&sessions.items(&id).await.unwrap());
    assert!(
        items.contains(&json!({"type": "compaction", "trigger": "manual", "state": "failed"})),
        "{items:?}"
    );
    assert!(
        items.contains(
            &json!({"type": "notice", "text": "This turn failed: Error: No messages to compact"})
        ),
        "{items:?}"
    );

    let id = fx.create(&sessions, "").await;
    until_kind(&mut sub, "session.state").await;
    sessions.command(&id, compact(Some("stop"))).await.unwrap();
    until_kind(&mut sub, "session.compact_started").await;
    assert!(sessions.items(&id).await.unwrap().turn_running);
    assert_eq!(sessions.interrupt(&id).await, Ok(()));
    let events = until_turn_over(&mut sub).await;
    assert!(
        events
            .iter()
            .any(|e| e["type"] == "session.turn_ended" && e["data"]["reason"] == "interrupted"),
        "{events:?}"
    );
    assert_eq!(attention(sessions.list().await.unwrap().0, &id), None);
    let items = items_json(&sessions.items(&id).await.unwrap());
    assert!(
        items.contains(&json!({"type": "compaction", "trigger": "manual", "state": "failed"})),
        "{items:?}"
    );
    assert!(
        items.contains(&json!({"type": "notice", "text": "Interrupted."})),
        "{items:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn queued_commands_can_be_cancelled() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "ended", START);
    fx.write_script(live(
        json!({}),
        json!({"prompts": [
            {"match": "slow", "steps": [delay(1000), turn_done()]},
            {"steps": [turn_done()]},
        ]}),
    ));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "slow").await;
    until_kind(&mut sub, "session.turn_started").await;
    assert_eq!(
        sessions.prompt(&id, "before", &[]).await,
        Ok("p2".to_string())
    );
    assert_eq!(
        sessions.command(&id, compact(None)).await,
        Ok("p3".to_string())
    );
    assert_eq!(
        sessions.prompt(&id, "after", &[]).await,
        Ok("p4".to_string())
    );
    until(&mut sub, "session.prompt_queued", |e| {
        e["data"]["queueId"] == "p4"
    })
    .await;

    assert_eq!(
        sessions.cancel_queued(&id, "p2").await,
        Err(SessionError::NotCancellable)
    );
    assert!(ready_now(&mut sub).await.is_empty());
    assert_eq!(sessions.cancel_queued(&id, "p3").await, Ok(()));
    let now = ready_now(&mut sub).await;
    assert_eq!(kinds(&now), ["session.prompt_dropped"]);
    assert_eq!(now[0]["data"], json!({"queueId": "p3"}));
    let view = sessions.items(&id).await.unwrap();
    let queued: Vec<&str> = view.queued.iter().map(|q| q.queue_id.as_str()).collect();
    assert_eq!(queued, ["p2", "p4"]);
    for gone in ["p3", "p99"] {
        assert_eq!(
            sessions.cancel_queued(&id, gone).await,
            Err(SessionError::NotQueued),
            "{gone}"
        );
    }

    until(&mut sub, "session.user_message", |e| {
        e["data"]["queueId"] == "p4"
    })
    .await;
    until_kind(&mut sub, "session.turn_ended").await;
    assert_eq!(
        sent_in_order(&fx),
        ["prompt slow", "add before", "add after"]
    );
    assert!(commands_run(&fx).is_empty());
    let view = sessions.items(&id).await.unwrap();
    assert!(
        view.items
            .iter()
            .all(|i| !matches!(i, Item::User { text, .. } if text.starts_with("/compact"))),
        "{:?}",
        view.items
    );

    assert_eq!(
        sessions.cancel_queued(&id, "p1").await,
        Err(SessionError::NotQueued)
    );
    sessions.command(&id, compact(None)).await.unwrap();
    assert_eq!(
        sessions.cancel_queued(&id, "p5").await,
        Err(SessionError::NotQueued)
    );

    assert_eq!(
        sessions.cancel_queued("01A", "p1").await,
        Err(SessionError::SessionEnded)
    );
    assert_eq!(
        sessions.cancel_queued("nope", "p1").await,
        Err(SessionError::SessionNotFound)
    );
}

fn stoppable_item(id: &str, kind: &str, stoppable: bool) -> Value {
    json!({
        "id": id,
        "kind": kind,
        "description": format!("Run {id}"),
        "startedAt": 1,
        "stoppable": stoppable
    })
}

fn stops(fx: &Fixture) -> Vec<String> {
    fx.driver
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            ScriptCall::StopTask { task_id, .. } => Some(task_id),
            _ => None,
        })
        .collect()
}

async fn until_background(sub: &mut Subscription, id: &str) -> Vec<Value> {
    until(sub, "session.state", |e| {
        e["session"] == id
            && e["data"]["background"]
                .as_array()
                .is_some_and(|b| !b.is_empty())
    })
    .await
}

#[tokio::test]
async fn stop_task_checks_the_list() {
    let a = stoppable_item("a", "shell", true);
    let s = stoppable_item("s", "scheduled", false);
    let fx = Fixture::new();
    fx.write_script(live(
        json!({}),
        on_prompt(json!([background(json!([a, s])), turn_done()])),
    ));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    until_background(&mut sub, &id).await;

    assert_eq!(sessions.stop_task(&id, "gone").await, Ok(()));
    assert!(stops(&fx).is_empty());
    assert_eq!(
        sessions.stop_task(&id, "s").await,
        Err(SessionError::TaskNotStoppable)
    );
    assert!(stops(&fx).is_empty());
    assert_eq!(sessions.stop_task(&id, "a").await, Ok(()));
    assert_eq!(stops(&fx), ["a"]);
    assert!(fx.driver.calls().contains(&ScriptCall::StopTask {
        agent_session_id: AS.to_string(),
        task_id: "a".to_string(),
    }));
    assert_eq!(sessions.stop_task(&id, "a").await, Ok(()));
    assert_eq!(stops(&fx), ["a", "a"]);

    sessions.end(&id).await.unwrap();
    until_ended(&mut sub, &id).await;
    assert_eq!(
        sessions.stop_task(&id, "a").await,
        Err(SessionError::SessionEnded)
    );
    assert_eq!(
        sessions.stop_task("nope", "a").await,
        Err(SessionError::SessionNotFound)
    );
    assert_eq!(stops(&fx), ["a", "a"]);
}

#[tokio::test]
async fn stop_task_leaves_the_turn() {
    let a = stoppable_item("a", "shell", true);
    let fx = Fixture::new();
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;

    fx.write_script(live(
        json!({"agentSessionId": null}),
        on_prompt(json!([background(json!([a]))])),
    ));
    let id = fx.create(&sessions, "go").await;
    until_background(&mut sub, &id).await;
    assert!(sessions.items(&id).await.unwrap().turn_running);
    assert_eq!(sessions.stop_task(&id, "a").await, Ok(()));
    assert!(sessions.items(&id).await.unwrap().turn_running);
    let events = ready_now(&mut sub).await;
    assert!(
        events.iter().all(|e| e["type"] != "session.turn_ended"
            && !(e["type"] == "session.state" && e["data"]["turnRunning"] == false)),
        "{events:?}"
    );

    fx.write_script(live(
        json!({"agentSessionId": null}),
        on_prompt(json!([background(json!([a])), turn_done()])),
    ));
    let idle = fx.create(&sessions, "go").await;
    until_background(&mut sub, &idle).await;
    until(&mut sub, "session.state", |e| {
        e["session"] == idle.as_str() && e["data"]["turnRunning"] == false
    })
    .await;
    assert_eq!(sessions.stop_task(&idle, "a").await, Ok(()));
    assert!(!sessions.items(&idle).await.unwrap().turn_running);
    let events = ready_now(&mut sub).await;
    assert!(
        events.iter().all(|e| e["type"] != "session.turn_started"),
        "{events:?}"
    );
    assert_eq!(stops(&fx), ["a", "a"]);
}

#[tokio::test(start_paused = true)]
async fn stop_task_reports_agent_errors() {
    let a = stoppable_item("a", "shell", true);
    let fx = Fixture::new();
    let with_stop = |stop: Value, steps: Value| {
        let mut rest = on_prompt(steps);
        rest["stopTask"] = stop;
        live(json!({"agentSessionId": null}), rest)
    };
    let idle = json!([background(json!([a])), turn_done()]);

    fx.write_script(with_stop(
        json!([{"reply": "reject", "message": "busy"}]),
        idle.clone(),
    ));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "one").await;
    until_background(&mut sub, &id).await;
    assert_eq!(
        sessions.stop_task(&id, "a").await,
        Err(SessionError::AgentError("busy".into()))
    );

    fx.write_script(with_stop(json!([{"reply": "hang"}]), idle.clone()));
    let before = tokio::time::Instant::now();
    let waiting = {
        let (sessions, id) = (sessions.clone(), id.clone());
        tokio::spawn(async move { sessions.stop_task(&id, "a").await })
    };
    tokio::task::yield_now().await;
    assert_eq!(sessions.prompt(&id, "two", &[]).await, Ok("p2".to_string()));
    until(&mut sub, "session.turn_ended", |e| {
        e["session"] == id.as_str()
    })
    .await;
    assert!(!waiting.is_finished());
    assert_eq!(
        waiting.await.unwrap(),
        Err(SessionError::AgentError(
            "no reply to stop within 8s".into()
        ))
    );
    assert!(before.elapsed() >= Duration::from_secs(8));
    assert!(before.elapsed() < Duration::from_secs(9));

    fx.write_script(with_stop(
        json!([{"reply": "hang"}]),
        json!([background(json!([a])), delay(3000), exited(json!("boom"))]),
    ));
    let other = fx.create(&sessions, "go").await;
    until_background(&mut sub, &other).await;
    assert_eq!(
        sessions.stop_task(&other, "a").await,
        Err(SessionError::SessionEnded)
    );

    fx.write_script(with_stop(json!([]), idle));
    let third = fx.create(&sessions, "go").await;
    until_background(&mut sub, &third).await;
    std::fs::write(&fx.script, "not json").unwrap();
    let got = sessions.stop_task(&third, "a").await;
    assert!(
        matches!(&got, Err(SessionError::AgentError(m)) if m.starts_with("script: ")),
        "{got:?}"
    );
}

struct DraftTool(bool);

#[async_trait::async_trait]
impl crate::agent_mcp::AgentTool for DraftTool {
    fn name(&self) -> &'static str {
        "fake_draw"
    }

    fn description(&self) -> &'static str {
        "Draws nothing."
    }

    fn input_schema(&self) -> Value {
        json!({"type": "object"})
    }

    fn auto_allow(&self) -> bool {
        self.0
    }

    fn prepare(
        &self,
        ctx: &crate::agent_mcp::ToolContext,
    ) -> Result<crate::agent_mcp::ToolPrep, crate::agent_mcp::ToolError> {
        Ok(crate::agent_mcp::ToolPrep {
            extra_dirs: vec![ctx.data_dir.join("drafts").join(&ctx.session)],
            guide: Some("## Fake".to_string()),
        })
    }

    async fn call(
        &self,
        _ctx: &crate::agent_mcp::ToolContext,
        _args: Value,
    ) -> crate::agent_mcp::ToolOutcome {
        crate::agent_mcp::ToolOutcome::Ok(String::new())
    }
}

fn open_with_agent_mcp(
    fx: &Fixture,
    tools: Vec<std::sync::Arc<dyn crate::agent_mcp::AgentTool>>,
) -> (Sessions, std::sync::Arc<crate::agent_mcp::AgentMcp>) {
    let agent_mcp = std::sync::Arc::new(crate::agent_mcp::AgentMcp::new(
        fx.data.clone(),
        7801,
        "0".to_string(),
        hub_base::log::Log::new(&fx.data),
        tools,
    ));
    (fx.open().with_agent_mcp(agent_mcp.clone()), agent_mcp)
}

fn start_mcps(fx: &Fixture) -> Vec<Option<hub_agent_base::session::script::ScriptMcp>> {
    fx.driver
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            ScriptCall::Start { agent_mcp, .. } => Some(agent_mcp),
            _ => None,
        })
        .collect()
}

fn guide_files(fx: &Fixture) -> Vec<std::path::PathBuf> {
    std::fs::read_dir(fx.data.join("agent-guides"))
        .map(|dir| dir.map(|entry| entry.unwrap().path()).collect())
        .unwrap_or_default()
}

#[tokio::test]
async fn create_gives_the_agent_a_launch_key() {
    let fx = Fixture::new();
    fx.write_script(live(json!({}), json!({})));
    let (sessions, agent_mcp) =
        open_with_agent_mcp(&fx, vec![std::sync::Arc::new(DraftTool(true))]);
    let id = fx.create(&sessions, "").await;

    let mcps = start_mcps(&fx);
    assert_eq!(mcps.len(), 1);
    let mcp = mcps[0].clone().expect("no agent_mcp");
    assert_eq!(mcp.mcp_url, "http://127.0.0.1:7801/mcp");
    assert_eq!(mcp.key.len(), 64);
    assert_eq!(
        mcp.guide_file,
        fx.data.join("agent-guides").join(format!("{id}.md"))
    );
    assert!(mcp.guide_file.is_file());
    assert_eq!(mcp.extra_dirs, [fx.data.join("drafts").join(&id)]);
    assert_eq!(mcp.auto_allow, ["fake_draw"]);
    assert!(mcp.allow_all);
    assert!(agent_mcp.active_sessions().contains(&id));
}

#[tokio::test]
async fn one_tool_that_asks_is_not_all() {
    let fx = Fixture::new();
    fx.write_script(live(json!({}), json!({})));
    let tools: Vec<std::sync::Arc<dyn crate::agent_mcp::AgentTool>> = vec![
        std::sync::Arc::new(DraftTool(true)),
        std::sync::Arc::new(DraftTool(false)),
    ];
    let (sessions, _agent_mcp) = open_with_agent_mcp(&fx, tools);
    fx.create(&sessions, "").await;
    let mcp = start_mcps(&fx).remove(0).expect("no agent_mcp");
    assert_eq!(mcp.auto_allow, ["fake_draw"]);
    assert!(!mcp.allow_all);
}

#[tokio::test]
async fn the_launch_key_ends_with_the_agent() {
    let fx = Fixture::new();
    fx.write_script(live(
        json!({"agentSessionId": null}),
        on_prompt(json!([exited(Value::Null)])),
    ));
    let (sessions, agent_mcp) =
        open_with_agent_mcp(&fx, vec![std::sync::Arc::new(DraftTool(true))]);
    let mut sub = subscribe(&sessions).await;

    let id = fx.create(&sessions, "").await;
    let guide = fx.data.join("agent-guides").join(format!("{id}.md"));
    assert!(agent_mcp.active_sessions().contains(&id));
    assert!(guide.is_file());
    sessions.end(&id).await.unwrap();
    until_ended(&mut sub, &id).await;
    assert!(!agent_mcp.active_sessions().contains(&id));
    assert!(!guide.exists());

    let id = fx.create(&sessions, "go").await;
    let guide = fx.data.join("agent-guides").join(format!("{id}.md"));
    until_ended(&mut sub, &id).await;
    assert!(!agent_mcp.active_sessions().contains(&id));
    assert!(!guide.exists());
}

#[tokio::test(start_paused = true)]
async fn the_launch_key_is_gone_when_the_end_is_first_told() {
    let fx = Fixture::new();
    fx.write_script(live(
        json!({}),
        on_prompt(json!([request("q1"), delay(1000), exited(Value::Null)])),
    ));
    let (sessions, agent_mcp) =
        open_with_agent_mcp(&fx, vec![std::sync::Arc::new(DraftTool(true))]);
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    until_kind(&mut sub, "session.request").await;
    assert!(agent_mcp.active_sessions().contains(&id));
    until_kind(&mut sub, "session.request_closed").await;
    assert!(!agent_mcp.active_sessions().contains(&id));
    until_ended(&mut sub, &id).await;
}

#[tokio::test]
async fn resume_gives_a_new_launch_key() {
    let fx = Fixture::new();
    let mut script = live(json!({}), json!({}));
    script["history"] = json!({ AS: {"items": []} });
    fx.write_script(script);
    let (sessions, agent_mcp) =
        open_with_agent_mcp(&fx, vec![std::sync::Arc::new(DraftTool(true))]);
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "").await;
    sessions.end(&id).await.unwrap();
    until_ended(&mut sub, &id).await;
    assert!(!agent_mcp.active_sessions().contains(&id));

    sessions.resume(&id, None).await.unwrap();
    let mcps = start_mcps(&fx);
    assert_eq!(mcps.len(), 2);
    let (first, again) = (mcps[0].clone().unwrap(), mcps[1].clone().unwrap());
    assert_eq!(again.key.len(), 64);
    assert_ne!(again.key, first.key);
    assert_eq!(again.guide_file, first.guide_file);
    assert!(again.guide_file.is_file());
    assert!(agent_mcp.active_sessions().contains(&id));
}

#[tokio::test]
async fn a_failed_start_drops_the_launch_key() {
    let fx = Fixture::new();
    fx.write_script(live(
        json!({"error": {"kind": "spawn", "message": "x"}}),
        json!({}),
    ));
    let (sessions, agent_mcp) =
        open_with_agent_mcp(&fx, vec![std::sync::Arc::new(DraftTool(true))]);
    assert!(
        sessions
            .create(&fx.ok.id, &fx.work_str(), "")
            .await
            .is_err()
    );
    assert!(start_mcps(&fx)[0].is_some());
    assert!(agent_mcp.active_sessions().is_empty());
    assert_eq!(guide_files(&fx), Vec::<std::path::PathBuf>::new());
}

#[tokio::test]
async fn no_tools_start_as_before() {
    let fx = Fixture::new();
    fx.write_script(live(json!({}), json!({})));
    let (sessions, _agent_mcp) = open_with_agent_mcp(&fx, Vec::new());
    fx.create(&sessions, "").await;
    assert_eq!(start_mcps(&fx), [None]);
    assert_eq!(guide_files(&fx), Vec::<std::path::PathBuf>::new());

    let fx = Fixture::new();
    fx.write_script(live(json!({}), json!({})));
    let sessions = fx.open();
    fx.create(&sessions, "").await;
    assert_eq!(start_mcps(&fx), [None]);
}

async fn end_if_empty(sessions: &Sessions, id: &str) -> bool {
    let handle = sessions.settle(id).await.expect("not running");
    let (reply, answer) = tokio::sync::oneshot::channel();
    assert!(
        handle
            .commands
            .send(super::Command::EndIfEmpty { reply })
            .is_ok()
    );
    answer.await.unwrap()
}

fn is_ending(sessions: &Sessions, id: &str) -> bool {
    match sessions.live().entries.get(id) {
        Some(super::Entry::Running(handle)) => handle.ending,
        _ => panic!("{id} does not run"),
    }
}

fn unclosing(ids: &[&str]) -> Value {
    let mut script = resumable(0, ids);
    script["live"]["close"] = json!({"exit": false});
    script
}

#[tokio::test(start_paused = true)]
async fn end_if_empty_ends_an_untouched_session() {
    let fx = Fixture::new();
    fx.write_script(unclosing(&[]));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "").await;
    assert!(!is_ending(&sessions, &id));

    assert!(end_if_empty(&sessions, &id).await);
    assert!(is_ending(&sessions, &id));
    assert_eq!(closes(&fx), 1);
    assert_eq!(
        sessions.prompt(&id, "late", &[]).await,
        Err(SessionError::SessionEnded)
    );
    until_ended(&mut sub, &id).await;
    assert!(prompts_sent(&fx).is_empty());
}

#[tokio::test(start_paused = true)]
async fn end_if_empty_leaves_the_others() {
    let fx = Fixture::new();
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let starting_with =
        |events: Value| live(json!({"agentSessionId": null, "events": events}), json!({}));

    fx.write_script(starting_with(json!([ev(
        "text",
        json!({"messageId": "m1", "delta": "Hello"})
    )])));
    let content = fx.create(&sessions, "").await;
    until_kind(&mut sub, "session.text").await;
    assert!(!end_if_empty(&sessions, &content).await);
    assert!(!is_ending(&sessions, &content));
    assert_eq!(sessions.prompt(&content, "go", &[]).await, Ok("p1".into()));

    fx.add_row("01A", &fx.ok, S1, "old", START);
    fx.add_row("01B", &fx.ok, S2, "unreadable", START);
    let mut script = resumable(0, &[S1]);
    script["history"][S2] = json!({"items": []});
    fx.write_script(script);
    for id in ["01A", "01B"] {
        sessions.resume(id, None).await.unwrap();
        assert!(!end_if_empty(&sessions, id).await, "{id}");
        assert!(!is_ending(&sessions, id));
        assert_eq!(sessions.prompt(id, "go", &[]).await, Ok("p1".into()));
    }

    fx.write_script(starting_with(json!([ev("turn_started", json!({}))])));
    let turn = fx.create(&sessions, "").await;
    until(&mut sub, "session.turn_started", |e| {
        e["session"] == turn.as_str()
    })
    .await;
    assert!(!end_if_empty(&sessions, &turn).await);
    assert!(!is_ending(&sessions, &turn));

    let mut script = starting_with(json!([]));
    script["live"]["addPrompts"] = json!([{"read": "never"}]);
    fx.write_script(script);
    let before = prompts_sent(&fx);
    assert_eq!(sessions.prompt(&turn, "unread", &[]).await, Ok("p1".into()));
    assert_eq!(prompts_sent(&fx), before);
    assert!(!end_if_empty(&sessions, &turn).await);
    assert!(!is_ending(&sessions, &turn));
    assert_eq!(sessions.items(&turn).await.unwrap().queued.len(), 1);
    assert_eq!(closes(&fx), 0);

    fx.write_script(unclosing(&[]));
    let ending = fx.create(&sessions, "").await;
    sessions.end(&ending).await.unwrap();
    assert!(!end_if_empty(&sessions, &ending).await);
    assert_eq!(closes(&fx), 1);
    until_ended(&mut sub, &ending).await;
}

async fn all_done() {
    tokio::time::sleep(Duration::from_secs(60)).await;
}

async fn until_closes(fx: &Fixture, count: usize) {
    while closes(fx) < count {
        tokio::task::yield_now().await;
    }
}

fn in_list(fx: &Fixture, id: &str) -> bool {
    fx.rows().iter().any(|r| r.0 == id)
}

fn removed(events: &[Value]) -> Vec<&str> {
    events
        .iter()
        .filter(|e| e["type"] == "session.removed")
        .map(|e| e["session"].as_str().unwrap())
        .collect()
}

#[tokio::test(start_paused = true)]
async fn resume_replaces_an_empty_session() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "old", START);
    fx.write_script(resumable(0, &[S1]));
    let sessions = fx.open();
    let empty = fx.create(&sessions, "").await;
    let mut sub = subscribe(&sessions).await;

    let view = sessions.resume("01A", Some(&empty)).await.unwrap();
    assert_eq!(view.id, "01A");
    assert_eq!(view.state, SessionState::Running);
    let events = until_kind(&mut sub, "session.removed").await;
    assert_eq!(removed(&events), [empty.as_str()]);
    assert!(
        events
            .iter()
            .any(|e| e["session"] == empty.as_str() && e["data"]["state"] == "ended"),
        "{events:?}"
    );
    assert_eq!(closes(&fx), 1);
    assert!(!in_list(&fx, &empty));
    let (views, _) = sessions.list().await.unwrap();
    assert_eq!(views.len(), 1);
    assert_eq!(views[0].state, SessionState::Running);
}

#[tokio::test(start_paused = true)]
async fn resume_of_a_running_session_still_replaces() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "old", START);
    fx.write_script(resumable(0, &[S1]));
    let sessions = fx.open();
    let empty = fx.create(&sessions, "").await;
    sessions.resume("01A", None).await.unwrap();
    let before = starts(&fx);
    let view = sessions.resume("01A", Some(&empty)).await.unwrap();
    assert_eq!(view.id, "01A");
    all_done().await;
    assert_eq!(starts(&fx), before);
    assert!(!in_list(&fx, &empty));

    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "old", START);
    fx.write_script(resumable(500, &[S1]));
    let sessions = fx.open();
    let empty = fx.create(&sessions, "").await;
    let before = starts(&fx);
    let first = {
        let sessions = sessions.clone();
        tokio::spawn(async move { sessions.resume("01A", None).await })
    };
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(starts(&fx), before + 1);
    let view = sessions.resume("01A", Some(&empty)).await.unwrap();
    assert_eq!(view.state, SessionState::Running);
    assert!(first.await.unwrap().is_ok());
    all_done().await;
    assert_eq!(starts(&fx), before + 1);
    assert!(!in_list(&fx, &empty));
}

#[tokio::test(start_paused = true)]
async fn resume_keeps_what_is_not_an_empty_session() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "old", START);
    fx.add_row("01B", &fx.ok, S2, "with a history", START);
    fx.write_script(resumable(0, &[S1, S2]));
    let sessions = fx.open();
    let other_agent = fx.add_agent(".claude-alt", "alt", true);
    let other_folder = fx.work.join("other");
    std::fs::create_dir(&other_folder).unwrap();

    let named = fx.create(&sessions, "").await;
    sessions.rename(&named, "Mine").await.unwrap();
    let pinned = fx.create(&sessions, "").await;
    sessions.set_pinned(&pinned, true).await.unwrap();
    let content = fx.create(&sessions, "hi").await;
    sessions.resume("01B", None).await.unwrap();
    let of_other_agent = sessions
        .create(&other_agent.id, &fx.work_str(), "")
        .await
        .unwrap()
        .id;
    let in_other_folder = sessions
        .create(&fx.ok.id, &other_folder.to_string_lossy(), "")
        .await
        .unwrap()
        .id;
    let itself = fx.create(&sessions, "").await;
    let ended = fx.create(&sessions, "").await;
    sessions.end(&ended).await.unwrap();
    all_done().await;
    assert_eq!(closes(&fx), 1);
    let mut sub = subscribe(&sessions).await;

    let cases = [
        ("01A", named.as_str()),
        ("01A", &pinned),
        ("01A", &content),
        ("01A", "01B"),
        ("01A", &of_other_agent),
        ("01A", &in_other_folder),
        ("01A", "nope"),
        ("01A", &ended),
        (&itself, &itself),
    ];
    for (id, replaces) in cases {
        let rows = fx.rows();
        let state = sessions.state_of(replaces).state;
        let view = sessions.resume(id, Some(replaces)).await.unwrap();
        assert_eq!(view.id, id);
        all_done().await;
        assert_eq!(sessions.state_of(replaces).state, state, "{replaces}");
        assert_eq!(fx.rows(), rows, "{replaces}");
        assert_eq!(closes(&fx), 1, "{replaces}");
    }
    assert!(removed(&ready_now(&mut sub).await).is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_failed_resume_replaces_nothing() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "old", START);
    fx.write_script(resumable(0, &[]));
    let sessions = fx.open();
    let empty = fx.create(&sessions, "").await;
    assert_eq!(
        sessions.resume("01A", Some(&empty)).await,
        Err(SessionError::AgentStartFailed(
            "This session's history is no longer available.".into()
        ))
    );
    all_done().await;
    assert!(in_list(&fx, &empty));
    assert_eq!(sessions.state_of(&empty).state, SessionState::Running);

    fx.write_script(resumable(0, &[S1]));
    sessions.resume("01A", None).await.unwrap();
    all_done().await;
    assert!(in_list(&fx, &empty));
    assert_eq!(sessions.state_of(&empty).state, SessionState::Running);
    assert_eq!(closes(&fx), 0);
}

#[tokio::test(start_paused = true)]
async fn replacing_does_not_hold_the_resume() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "old", START);
    fx.write_script(unclosing(&[S1]));
    let sessions = fx.open();
    let empty = fx.create(&sessions, "").await;
    let agent_session = fx.rows().into_iter().find(|r| r.0 == empty).unwrap().2;
    let mut sub = subscribe(&sessions).await;

    let before = tokio::time::Instant::now();
    sessions.resume("01A", Some(&empty)).await.unwrap();
    assert!(before.elapsed() < Duration::from_secs(1));
    until_closes(&fx, 1).await;
    assert!(in_list(&fx, &empty));
    assert_eq!(kills_of(&fx, &agent_session), 0);

    until_kind(&mut sub, "session.removed").await;
    assert!(before.elapsed() >= super::END_GRACE);
    assert_eq!(kills_of(&fx, &agent_session), 1);
    assert!(!in_list(&fx, &empty));
}

#[tokio::test(start_paused = true)]
async fn a_replaced_session_is_not_resumed() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "old", START);
    fx.write_script(unclosing(&[S1]));
    let sessions = fx.open();
    let empty = fx.create(&sessions, "").await;
    sessions.resume("01A", Some(&empty)).await.unwrap();
    until_closes(&fx, 1).await;
    let before = starts(&fx);
    assert_eq!(
        sessions.resume(&empty, None).await,
        Err(SessionError::SessionNotFound)
    );
    all_done().await;
    assert_eq!(starts(&fx), before);
    assert!(!in_list(&fx, &empty));
}

#[tokio::test(start_paused = true)]
async fn replacing_goes_on_without_the_caller() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "old", START);
    fx.write_script(resumable(500, &[S1]));
    let sessions = fx.open();
    let empty = fx.create(&sessions, "").await;
    let gave_up = tokio::time::timeout(
        Duration::from_millis(100),
        sessions.resume("01A", Some(&empty)),
    )
    .await;
    assert!(gave_up.is_err());
    all_done().await;
    assert_eq!(sessions.state_of("01A").state, SessionState::Running);
    assert!(!in_list(&fx, &empty));
}

#[tokio::test(start_paused = true)]
async fn a_session_named_or_pinned_while_ending_stays() {
    for named in [true, false] {
        let fx = Fixture::new();
        fx.add_row("01A", &fx.ok, S1, "old", START);
        fx.write_script(unclosing(&[S1]));
        let sessions = fx.open();
        let empty = fx.create(&sessions, "").await;
        let mut sub = subscribe(&sessions).await;
        sessions.resume("01A", Some(&empty)).await.unwrap();
        until_closes(&fx, 1).await;
        if named {
            sessions.rename(&empty, "Mine").await.unwrap();
        } else {
            sessions.set_pinned(&empty, true).await.unwrap();
        }
        assert_eq!(sessions.state_of(&empty).state, SessionState::Running);
        all_done().await;

        let view = listed(sessions.list().await.unwrap().0, &empty);
        assert_eq!(view.state, SessionState::Ended);
        assert_eq!(view.title, if named { "Mine" } else { "" });
        assert_eq!(view.pinned_at.is_some(), !named);
        assert!(removed(&ready_now(&mut sub).await).is_empty());
    }
}

pub(crate) fn prompts_added(fx: &Fixture) -> Vec<(String, String)> {
    fx.driver
        .calls()
        .into_iter()
        .filter_map(|c| match c {
            ScriptCall::AddPrompt {
                prompt_id, text, ..
            } => Some((prompt_id, text)),
            _ => None,
        })
        .collect()
}

fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
    expected
        .iter()
        .map(|(id, text)| (id.to_string(), text.to_string()))
        .collect()
}

pub(crate) fn data_of<'a>(events: &'a [Value], kind: &str) -> Vec<&'a Value> {
    events
        .iter()
        .filter(|e| e["type"] == kind)
        .map(|e| &e["data"])
        .collect()
}

async fn queued_json(sessions: &Sessions, id: &str) -> Value {
    serde_json::to_value(sessions.items(id).await.unwrap().queued).unwrap()
}

async fn user_items(sessions: &Sessions, id: &str) -> Vec<(String, bool, bool)> {
    sessions
        .items(id)
        .await
        .unwrap()
        .items
        .into_iter()
        .filter_map(|item| match item {
            Item::User {
                text,
                sent,
                mid_turn,
                ..
            } => Some((text, sent, mid_turn)),
            _ => None,
        })
        .collect()
}

fn user(text: &str, sent: bool, mid_turn: bool) -> (String, bool, bool) {
    (text.to_string(), sent, mid_turn)
}

pub(crate) async fn until_idle(sub: &mut Subscription) -> Vec<Value> {
    until_kind(sub, "session.updated").await
}

#[tokio::test(start_paused = true)]
async fn prompts_go_to_the_agent_while_it_works() {
    let fx = Fixture::new();
    fx.write_script(live(
        json!({}),
        on_prompt(json!([
            delay(1000),
            ev("text", json!({"messageId": "m1", "delta": "Plan B then"})),
            turn_done()
        ])),
    ));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    let mut events = until_kind(&mut sub, "session.turn_started").await;

    assert_eq!(
        sessions.prompt(&id, "Use plan B", &[]).await,
        Ok("p2".into())
    );
    assert_eq!(prompts_added(&fx), pairs(&[("p2", "Use plan B")]));
    let now = ready_now(&mut sub).await;
    assert_eq!(kinds(&now), ["session.prompt_queued"]);
    assert_eq!(
        queued_json(&sessions, &id).await,
        json!([{"queueId": "p2", "text": "Use plan B"}])
    );

    let read = until_kind(&mut sub, "session.user_message").await;
    assert_eq!(
        read.last().unwrap()["data"],
        json!({"queueId": "p2", "text": "Use plan B", "midTurn": true})
    );
    assert_eq!(queued_json(&sessions, &id).await, json!([]));
    events.extend(read);
    events.extend(until_idle(&mut sub).await);
    assert_eq!(data_of(&events, "session.turn_started").len(), 1);
    assert_eq!(data_of(&events, "session.turn_ended").len(), 1);
    assert!(data_of(&events, "session.prompt_taken").is_empty());
    let items = items_json(&sessions.items(&id).await.unwrap());
    assert_eq!(
        items[..2],
        [
            json!({"type": "user", "text": "go"}),
            json!({"type": "user", "text": "Use plan B", "midTurn": true}),
        ]
    );
    assert_eq!(items[2]["type"], "assistant");
    assert_eq!(prompts_sent(&fx), ["go"]);
}

#[tokio::test(start_paused = true)]
async fn prompts_keep_their_order() {
    let fx = Fixture::new();
    fx.write_script(live(
        json!({}),
        on_prompt(json!([delay(1000), turn_done()])),
    ));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    until_kind(&mut sub, "session.turn_started").await;
    for text in ["a", "b", "c"] {
        sessions.prompt(&id, text, &[]).await.unwrap();
    }
    assert_eq!(
        prompts_added(&fx),
        pairs(&[("p2", "a"), ("p3", "b"), ("p4", "c")])
    );
    let events = until_idle(&mut sub).await;
    assert_eq!(
        data_of(&events, "session.user_message"),
        [
            &json!({"queueId": "p2", "text": "a", "midTurn": true}),
            &json!({"queueId": "p3", "text": "b", "midTurn": true}),
            &json!({"queueId": "p4", "text": "c", "midTurn": true}),
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn a_prompt_between_turns_is_added() {
    let fx = Fixture::new();
    let mut rest = on_prompt(json!([delay(100), turn_done()]));
    rest["addPrompts"] = json!([{"match": "two", "read": "turn", "turnDelayMs": 1000}]);
    fx.write_script(live(json!({}), rest));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    until_kind(&mut sub, "session.turn_started").await;
    sessions.prompt(&id, "two", &[]).await.unwrap();
    until_idle(&mut sub).await;
    assert!(!sessions.items(&id).await.unwrap().turn_running);

    sessions.prompt(&id, "three", &[]).await.unwrap();
    assert_eq!(prompts_sent(&fx), ["go"]);
    assert_eq!(prompts_added(&fx), pairs(&[("p2", "two"), ("p3", "three")]));
    let events = without_state(until_idle(&mut sub).await);
    assert_eq!(
        kinds(&events),
        [
            "session.prompt_queued",
            "session.turn_started",
            "session.user_message",
            "session.user_message",
            "session.turn_ended",
        ]
    );
    assert_eq!(events[2]["data"], json!({"queueId": "p2", "text": "two"}));
    assert_eq!(
        events[3]["data"],
        json!({"queueId": "p3", "text": "three", "midTurn": true})
    );
}

#[tokio::test(start_paused = true)]
async fn a_queued_command_waits_for_the_unread() {
    let fx = Fixture::new();
    let mut rest = on_prompt(json!([delay(100), turn_done()]));
    rest["addPrompts"] = json!([{"read": "turn", "turnDelayMs": 1000}]);
    fx.write_script(live(json!({"agentSessionId": null}), rest));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    until_kind(&mut sub, "session.turn_started").await;
    sessions.command(&id, compact(None)).await.unwrap();
    sessions.prompt(&id, "after", &[]).await.unwrap();
    assert_eq!(
        prompts_added(&fx),
        pairs(&[("p3", "after")]),
        "not behind the command"
    );
    until_idle(&mut sub).await;
    assert_eq!(
        queued_json(&sessions, &id).await,
        json!([
            {"queueId": "p2", "text": "/compact", "command": {"name": "compact"}},
            {"queueId": "p3", "text": "after"},
        ])
    );
    assert!(commands_run(&fx).is_empty(), "a prompt is unread");
    let events = until(&mut sub, "session.user_message", |e| {
        e["data"]["queueId"] == "p2"
    })
    .await;
    assert_eq!(
        kinds(&without_state(events)),
        [
            "session.turn_started",
            "session.user_message",
            "session.turn_ended",
            "session.user_message",
        ]
    );
    until_idle(&mut sub).await;

    let mut rest = on_prompt(json!([
        delay(100),
        turn_done(),
        delay(1000),
        ev(
            "prompt_dropped",
            json!({"promptId": "p2", "reason": "late"})
        ),
    ]));
    rest["addPrompts"] = json!([{"read": "never"}]);
    fx.write_script(live(json!({"agentSessionId": null}), rest));
    let id = fx.create(&sessions, "go").await;
    until_kind(&mut sub, "session.turn_started").await;
    sessions.prompt(&id, "lost", &[]).await.unwrap();
    sessions.command(&id, compact(None)).await.unwrap();
    until_idle(&mut sub).await;
    assert_eq!(commands_run(&fx).len(), 1, "only the one before");
    let events = without_state(until_kind(&mut sub, "session.turn_started").await);
    assert_eq!(
        kinds(&events),
        [
            "session.prompt_dropped",
            "session.user_message",
            "session.turn_started"
        ]
    );
    assert_eq!(events[1]["data"]["queueId"], "p3");
    assert_eq!(commands_run(&fx).len(), 2);
}

#[tokio::test(start_paused = true)]
async fn refused_prompts_are_not_sent() {
    let fx = Fixture::new();
    let mut rest = on_prompt(json!([
        delay(1000),
        ev(
            "prompt_dropped",
            json!({"promptId": "p3", "reason": "blocked by a hook"})
        ),
        ev("prompt_dropped", json!({"promptId": "p99", "reason": null})),
        ev("prompt_taken", json!({"promptId": "p99", "midTurn": true})),
        ev("prompt_deferred", json!({"promptId": "p99"})),
        turn_done(),
    ]));
    rest["addPrompts"] = json!([
        {"match": "now", "error": {"kind": "rejected", "message": "no"}},
        {"read": "never"},
    ]);
    fx.write_script(live(json!({}), rest));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    until_kind(&mut sub, "session.turn_started").await;

    assert_eq!(
        sessions.prompt(&id, "now", &[]).await,
        Err(SessionError::AgentRejected("no".into()))
    );
    let now = ready_now(&mut sub).await;
    assert_eq!(
        kinds(&now),
        ["session.prompt_queued", "session.prompt_dropped"]
    );
    assert_eq!(now[1]["data"], json!({"queueId": "p2"}));
    assert_eq!(queued_json(&sessions, &id).await, json!([]));

    assert_eq!(sessions.prompt(&id, "later", &[]).await, Ok("p3".into()));
    let events = without_state(until_idle(&mut sub).await);
    assert_eq!(
        kinds(&events),
        [
            "session.prompt_queued",
            "session.prompt_dropped",
            "session.turn_ended"
        ]
    );
    assert_eq!(
        events[1]["data"],
        json!({"queueId": "p3", "reason": "blocked by a hook"})
    );
    assert_eq!(
        user_items(&sessions, &id).await,
        [
            user("go", true, false),
            user("now", false, false),
            user("later", false, false)
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn stop_and_the_unread() {
    let fx = Fixture::new();
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let unread = json!([{"queueId": "p2", "text": "more"}]);
    let cases = [
        (json!({"reply": "ok"}), Ok(())),
        (
            json!({"reply": "reject", "message": "busy"}),
            Err("busy".to_string()),
        ),
        (
            json!({"reply": "hang"}),
            Err("no reply to interrupt within 8s".to_string()),
        ),
    ];
    for (interrupt, expected) in cases {
        let mut rest = on_prompt(json!([]));
        rest["addPrompts"] = json!([{"read": "never"}]);
        rest["interrupt"] = interrupt.clone();
        fx.write_script(live(json!({"agentSessionId": null}), rest));
        let id = fx.create(&sessions, "go").await;
        until_kind(&mut sub, "session.turn_started").await;
        sessions.prompt(&id, "more", &[]).await.unwrap();
        sessions.command(&id, compact(None)).await.unwrap();
        ready_now(&mut sub).await;

        let before = tokio::time::Instant::now();
        let stopping = {
            let (sessions, id) = (sessions.clone(), id.clone());
            tokio::spawn(async move { sessions.interrupt(&id).await })
        };
        let events = until_kind(&mut sub, "session.prompt_dropped").await;
        assert_eq!(
            events.last().unwrap()["data"],
            json!({"queueId": "p3"}),
            "{interrupt}"
        );
        assert!(before.elapsed() < Duration::from_secs(1));
        let result = stopping.await.unwrap();
        if expected.is_ok() {
            assert_eq!(result, Ok(()));
            let events = without_state(until_idle(&mut sub).await);
            assert_eq!(
                kinds(&events),
                ["session.prompt_dropped", "session.turn_ended"]
            );
            assert_eq!(events[0]["data"], json!({"queueId": "p2"}));
            assert_eq!(queued_json(&sessions, &id).await, json!([]));
            assert_eq!(
                user_items(&sessions, &id).await,
                [user("go", true, false), user("more", false, false)]
            );
        } else {
            assert_eq!(result.map_err(|e| e.to_string()), expected, "{interrupt}");
            if interrupt["reply"] == "hang" {
                assert!(before.elapsed() >= Duration::from_secs(8));
                assert!(before.elapsed() < Duration::from_secs(9));
            }
            assert!(ready_now(&mut sub).await.is_empty(), "{interrupt}");
            assert_eq!(queued_json(&sessions, &id).await, unread, "{interrupt}");
            assert_eq!(user_items(&sessions, &id).await, [user("go", true, false)]);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_prompt_sent_while_stopping() {
    let fx = Fixture::new();
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let given_up = ev("prompt_dropped", json!({"promptId": "p2", "reason": null}));
    for (steps, read) in [
        (json!([delay(1000), given_up]), false),
        (json!([delay(1000)]), true),
    ] {
        let mut rest = on_prompt(json!([]));
        rest["interrupt"] = json!({"steps": steps});
        fx.write_script(live(json!({"agentSessionId": null}), rest));
        let id = fx.create(&sessions, "go").await;
        until_kind(&mut sub, "session.turn_started").await;
        assert_eq!(sessions.interrupt(&id).await, Ok(()));
        sessions.prompt(&id, "wait", &[]).await.unwrap();
        let events = without_state(until_idle(&mut sub).await);
        if read {
            assert_eq!(
                kinds(&events),
                ["session.prompt_queued", "session.turn_ended"]
            );
            let events = without_state(until_idle(&mut sub).await);
            assert_eq!(
                kinds(&events),
                [
                    "session.turn_started",
                    "session.user_message",
                    "session.turn_ended"
                ]
            );
            assert_eq!(events[1]["data"], json!({"queueId": "p2", "text": "wait"}));
        } else {
            assert_eq!(
                kinds(&events),
                [
                    "session.prompt_queued",
                    "session.prompt_dropped",
                    "session.turn_ended"
                ]
            );
        }
        assert_eq!(queued_json(&sessions, &id).await, json!([]));
    }
}

#[tokio::test(start_paused = true)]
async fn stop_between_turns_takes_the_unread_back() {
    let fx = Fixture::new();
    let mut rest = on_prompt(json!([delay(100), turn_done()]));
    rest["addPrompts"] = json!([{"read": "turn", "turnDelayMs": 1000}]);
    fx.write_script(live(json!({}), rest));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    until_kind(&mut sub, "session.turn_started").await;
    sessions.prompt(&id, "two", &[]).await.unwrap();
    until_idle(&mut sub).await;
    assert_eq!(sessions.interrupt(&id).await, Ok(()));
    let events = until_kind(&mut sub, "session.prompt_dropped").await;
    assert_eq!(kinds(&events), ["session.prompt_dropped"]);
    assert!(!sessions.items(&id).await.unwrap().turn_running);
    sessions.prompt(&id, "three", &[]).await.unwrap();
    assert_eq!(prompts_sent(&fx), ["go", "three"]);
}

#[tokio::test(start_paused = true)]
async fn deferred_prompts_come_before_the_next() {
    let fx = Fixture::new();
    let rest = json!({
        "prompts": [{"match": "next", "steps": [turn_done()]}, {"steps": []}],
        "addPrompts": [{"read": "never"}],
        "interrupt": {"unread": "defer"},
    });
    fx.write_script(live(json!({}), rest));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    until_kind(&mut sub, "session.turn_started").await;
    sessions.prompt(&id, "more", &[]).await.unwrap();
    assert_eq!(sessions.interrupt(&id).await, Ok(()));
    let events = without_state(until_idle(&mut sub).await);
    assert_eq!(
        kinds(&events),
        [
            "session.prompt_queued",
            "session.prompt_deferred",
            "session.turn_ended"
        ]
    );
    assert_eq!(events[1]["data"], json!({"queueId": "p2"}));
    assert_eq!(
        queued_json(&sessions, &id).await,
        json!([{"queueId": "p2", "text": "more", "deferred": true}])
    );
    assert_eq!(user_items(&sessions, &id).await, [user("go", true, false)]);
    assert_eq!(
        sessions.cancel_queued(&id, "p2").await,
        Err(SessionError::NotCancellable)
    );
    sessions.command(&id, compact(None)).await.unwrap();
    let events = until_idle(&mut sub).await;
    assert_eq!(
        data_of(&events, "session.user_message"),
        [&json!({"queueId": "p3", "text": "/compact"})]
    );

    sessions.prompt(&id, "next", &[]).await.unwrap();
    assert_eq!(prompts_sent(&fx), ["go", "next"]);
    let events = without_state(until_idle(&mut sub).await);
    assert_eq!(
        kinds(&events),
        [
            "session.prompt_queued",
            "session.turn_started",
            "session.user_message",
            "session.user_message",
            "session.turn_ended"
        ]
    );
    assert_eq!(events[2]["data"], json!({"queueId": "p2", "text": "more"}));
    assert_eq!(events[3]["data"], json!({"queueId": "p4", "text": "next"}));
    assert_eq!(queued_json(&sessions, &id).await, json!([]));
    assert_eq!(
        user_items(&sessions, &id).await,
        [
            user("go", true, false),
            user("/compact", true, false),
            user("more", true, false),
            user("next", true, false)
        ]
    );
}

struct Fed {
    events: tokio::sync::mpsc::UnboundedReceiver<SessionEvent>,
    calls: Arc<Mutex<Vec<String>>>,
}

impl Fed {
    fn note(&self, call: String) {
        self.calls.lock().unwrap().push(call);
    }
}

fn accepted() -> Result<Reply, DriverError> {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let _ = sender.send(Ok(()));
    Ok(receiver)
}

#[async_trait::async_trait]
impl LiveSession for Fed {
    fn agent_session_id(&self) -> &str {
        AS
    }

    async fn next_event(&mut self) -> Option<SessionEvent> {
        self.events.recv().await
    }

    async fn prompt(
        &mut self,
        prompt: &hub_agent_base::session::Prompt,
    ) -> Result<(), DriverError> {
        self.note(format!("prompt {}", prompt.text));
        Ok(())
    }

    async fn add_prompt(
        &mut self,
        prompt_id: &str,
        prompt: &hub_agent_base::session::Prompt,
    ) -> Result<(), DriverError> {
        self.note(format!("add {prompt_id} {}", prompt.text));
        Ok(())
    }

    async fn send_now(&mut self, force: bool) -> Result<Reply, DriverError> {
        self.note(format!("send_now {force}"));
        accepted()
    }

    fn can_send_now(&self) -> bool {
        true
    }

    async fn run_command(&mut self, cmd: &HubCommand) -> Result<(), DriverError> {
        self.note(format!("command {}", cmd.name()));
        Ok(())
    }

    async fn interrupt(&mut self) -> Result<Reply, DriverError> {
        self.note("interrupt".to_string());
        accepted()
    }

    async fn answer(
        &mut self,
        _: &str,
        _: hub_agent_base::session::Answer,
    ) -> Result<(), DriverError> {
        Ok(())
    }

    async fn set_model(&mut self, _: &str) -> Result<Reply, DriverError> {
        accepted()
    }

    async fn set_mode(&mut self, _: &str) -> Result<Reply, DriverError> {
        accepted()
    }

    async fn close(&mut self) {
        self.note("close".to_string());
    }

    fn kill(&mut self) {}
}

struct FedDriver {
    inner: Arc<dyn SessionDriver>,
    live: Mutex<Option<Fed>>,
}

#[async_trait::async_trait]
impl SessionDriver for FedDriver {
    async fn history(
        &self,
        ctx: AgentCtx<'_>,
        agent_session_id: &str,
        cwd: &std::path::Path,
    ) -> Result<Transcript, DriverError> {
        self.inner.history(ctx, agent_session_id, cwd).await
    }

    async fn list_existing(
        &self,
        ctx: AgentCtx<'_>,
        cwd: &std::path::Path,
    ) -> Result<Vec<ExistingSession>, DriverError> {
        self.inner.list_existing(ctx, cwd).await
    }

    async fn start(
        &self,
        _ctx: AgentCtx<'_>,
        _spec: StartSpec,
    ) -> Result<Box<dyn LiveSession>, DriverError> {
        let live = self.live.lock().unwrap().take();
        Ok(Box::new(live.expect("started once")))
    }
}

struct Feed {
    events: tokio::sync::mpsc::UnboundedSender<SessionEvent>,
    calls: Arc<Mutex<Vec<String>>>,
}

impl Feed {
    fn open(fx: &Fixture) -> (Sessions, Feed) {
        let (events, receiver) = tokio::sync::mpsc::unbounded_channel();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let driver = FedDriver {
            inner: fx.driver.clone(),
            live: Mutex::new(Some(Fed {
                events: receiver,
                calls: calls.clone(),
            })),
        };
        let feed = Feed { events, calls };
        feed.put(
            "ready",
            json!({"agentSessionId": AS, "models": [], "model": null, "modes": [], "mode": null,
                   "efforts": [], "effort": null}),
        );
        (fx.open_with(Some(fx.env()), Arc::new(driver)), feed)
    }

    fn put(&self, kind: &str, data: Value) {
        self.events
            .send(serde_json::from_value(ev(kind, data)).unwrap())
            .unwrap();
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

#[tokio::test(start_paused = true)]
async fn deferred_prompts_outlive_a_failed_turn() {
    let fx = Fixture::new();
    let (sessions, feed) = Feed::open(&fx);
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    feed.put("turn_started", json!({}));
    until_kind(&mut sub, "session.turn_started").await;
    sessions.prompt(&id, "one", &[]).await.unwrap();
    let error = json!({"reason": "error", "message": "boom"});
    feed.put("turn_ended", error.clone());
    until_idle(&mut sub).await;
    sessions.command(&id, compact(None)).await.unwrap();
    assert_eq!(feed.calls(), ["prompt go", "add p2 one"]);
    feed.put("prompt_deferred", json!({"promptId": "p2"}));
    until(&mut sub, "session.user_message", |e| {
        e["data"]["queueId"] == "p3"
    })
    .await;
    assert_eq!(feed.calls().last().unwrap(), "command compact");
    feed.put("turn_started", json!({}));
    feed.put("turn_ended", json!({"reason": "done"}));
    until_idle(&mut sub).await;

    sessions.prompt(&id, "two", &[]).await.unwrap();
    assert_eq!(feed.calls().last().unwrap(), "prompt two");
    feed.put("turn_started", json!({}));
    let events = until_kind(&mut sub, "session.turn_started").await;
    assert!(data_of(&events, "session.user_message").is_empty());
    assert_eq!(
        queued_json(&sessions, &id).await,
        json!([
            {"queueId": "p2", "text": "one", "deferred": true},
            {"queueId": "p4", "text": "two"},
        ])
    );
    assert_eq!(
        sessions.cancel_queued(&id, "p4").await,
        Err(SessionError::NotCancellable)
    );
    feed.put("turn_ended", error);
    let events = without_state(until_idle(&mut sub).await);
    assert_eq!(
        kinds(&events),
        ["session.user_message", "session.turn_ended"]
    );
    assert_eq!(events[0]["data"], json!({"queueId": "p4", "text": "two"}));
    assert_eq!(
        queued_json(&sessions, &id).await,
        json!([{"queueId": "p2", "text": "one", "deferred": true}])
    );

    sessions.prompt(&id, "three", &[]).await.unwrap();
    feed.put("turn_started", json!({}));
    until_kind(&mut sub, "session.turn_started").await;
    sessions.prompt(&id, "four", &[]).await.unwrap();
    feed.put("prompt_taken", json!({"promptId": "p2", "midTurn": false}));
    feed.put("prompt_taken", json!({"promptId": "p6", "midTurn": true}));
    feed.put("turn_ended", json!({"reason": "done"}));
    let events = until_idle(&mut sub).await;
    assert_eq!(
        data_of(&events, "session.user_message"),
        [
            &json!({"queueId": "p2", "text": "one"}),
            &json!({"queueId": "p5", "text": "three"}),
            &json!({"queueId": "p6", "text": "four", "midTurn": true}),
        ]
    );
    assert_eq!(queued_json(&sessions, &id).await, json!([]));
}

#[tokio::test(start_paused = true)]
async fn the_end_drops_the_unread() {
    for by_user in [false, true] {
        let fx = Fixture::new();
        let (sessions, feed) = Feed::open(&fx);
        let mut sub = subscribe(&sessions).await;
        let id = fx.create(&sessions, "go").await;
        feed.put("turn_started", json!({}));
        until_kind(&mut sub, "session.turn_started").await;
        sessions.prompt(&id, "stopped", &[]).await.unwrap();
        sessions.interrupt(&id).await.unwrap();
        feed.put("prompt_deferred", json!({"promptId": "p2"}));
        feed.put("turn_ended", json!({"reason": "interrupted"}));
        until_idle(&mut sub).await;
        sessions.prompt(&id, "next", &[]).await.unwrap();
        feed.put("turn_started", json!({}));
        until_kind(&mut sub, "session.turn_started").await;
        sessions.prompt(&id, "ending", &[]).await.unwrap();
        sessions.command(&id, compact(None)).await.unwrap();
        sessions.prompt(&id, "unread", &[]).await.unwrap();
        ready_now(&mut sub).await;
        if by_user {
            sessions.end(&id).await.unwrap();
        }
        feed.put("prompt_deferred", json!({"promptId": "p4"}));
        feed.put("exited", json!({"reason": null}));

        let events = without_state(until_ended_raw(&mut sub, &id).await);
        assert_eq!(
            events
                .iter()
                .map(|e| (e["type"].as_str().unwrap(), e["data"]["queueId"].as_str()))
                .collect::<Vec<_>>(),
            [
                ("session.prompt_deferred", Some("p4")),
                ("session.user_message", Some("p3")),
                ("session.prompt_dropped", Some("p5")),
                ("session.prompt_dropped", Some("p6")),
            ],
            "by the user: {by_user}"
        );
        assert!(
            events
                .iter()
                .all(|e| e["type"] != "session.prompt_dropped" || e["data"].get("reason").is_none())
        );
        assert!(!feed.calls().contains(&"command compact".to_string()));
    }
}

async fn until_ended_raw(sub: &mut Subscription, id: &str) -> Vec<Value> {
    let mut events = until_ended(sub, id).await;
    events.pop();
    events
}

#[tokio::test(start_paused = true)]
async fn a_prompt_leaves_the_request_open() {
    let fx = Fixture::new();
    let mut rest = on_prompt(json!([request("q1")]));
    rest["answers"] = json!([{"steps": [turn_done()]}]);
    fx.write_script(live(json!({}), rest));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    until(&mut sub, "session.state", |e| {
        e["data"]["state"] == "waiting"
    })
    .await;
    sessions.prompt(&id, "by the way", &[]).await.unwrap();
    assert_eq!(prompts_added(&fx), pairs(&[("p2", "by the way")]));
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(kinds(&ready_now(&mut sub).await), ["session.prompt_queued"]);
    let view = sessions.items(&id).await.unwrap();
    assert_eq!(view.pending.len(), 1);
    assert_eq!(view.session.state, SessionState::Waiting);
    sessions.answer(&id, "g1-q1", allow("allow")).await.unwrap();
    let events = without_state(until_idle(&mut sub).await);
    assert_eq!(
        kinds(&events),
        [
            "session.request_closed",
            "session.user_message",
            "session.turn_ended"
        ]
    );
    assert_eq!(events[1]["data"]["midTurn"], true);
}

#[tokio::test(start_paused = true)]
async fn end_if_empty_counts_the_unread() {
    let fx = Fixture::new();
    let (sessions, feed) = Feed::open(&fx);
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "").await;
    feed.put("turn_started", json!({}));
    until_kind(&mut sub, "session.turn_started").await;
    sessions.prompt(&id, "more", &[]).await.unwrap();
    feed.put("turn_ended", json!({"reason": "done"}));
    until_idle(&mut sub).await;
    assert!(!end_if_empty(&sessions, &id).await, "unread");
    feed.put("prompt_deferred", json!({"promptId": "p1"}));
    until_kind(&mut sub, "session.prompt_deferred").await;
    assert!(!end_if_empty(&sessions, &id).await, "deferred");
}

fn send_nows(fx: &Fixture) -> Vec<bool> {
    fx.driver
        .calls()
        .into_iter()
        .filter_map(|c| match c {
            ScriptCall::SendNow { force, .. } => Some(force),
            _ => None,
        })
        .collect()
}

fn unread_script(steps: Value, rest: Value) -> Value {
    let mut script = live(json!({"agentSessionId": null, "canSendNow": true}), rest);
    script["live"]["prompts"] = json!([{ "steps": steps }]);
    script["live"]["addPrompts"] = json!([{"read": "never"}]);
    script
}

async fn with_unread(
    fx: &Fixture,
    sessions: &Sessions,
    sub: &mut Subscription,
    script: Value,
    texts: &[&str],
) -> String {
    fx.write_script(script);
    let id = fx.create(sessions, "go").await;
    until_kind(sub, "session.turn_started").await;
    for text in texts {
        sessions.prompt(&id, text, &[]).await.unwrap();
    }
    ready_now(sub).await;
    id
}

fn spawn_send_now(
    sessions: &Sessions,
    id: &str,
) -> tokio::task::JoinHandle<Result<(), SessionError>> {
    let (sessions, id) = (sessions.clone(), id.to_string());
    tokio::spawn(async move { sessions.send_now(&id).await })
}

async fn until_sending(sub: &mut Subscription, sending: bool) -> Vec<Value> {
    until(sub, "session.send_now", |e| {
        e["data"] == json!({ "sending": sending })
    })
    .await
}

async fn timed(sessions: &Sessions, id: &str) -> (Result<(), SessionError>, Duration) {
    let before = tokio::time::Instant::now();
    let result = sessions.send_now(id).await;
    (result, before.elapsed())
}

fn about(took: Duration, secs: u64) -> bool {
    took >= Duration::from_secs(secs) && took < Duration::from_millis(secs * 1000 + 500)
}

#[tokio::test(start_paused = true)]
async fn send_now_reads_every_unread_prompt() {
    let fx = Fixture::new();
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let script = unread_script(
        json!([delay(100_000), delay(1000), turn_done()]),
        json!({"sendNow": {"delayMs": 500}}),
    );
    let id = with_unread(&fx, &sessions, &mut sub, script, &["a", "b"]).await;
    let (result, took) = timed(&sessions, &id).await;
    assert_eq!(result, Ok(()));
    assert!(took < Duration::from_secs(1), "{took:?}");
    assert_eq!(send_nows(&fx), [false]);
    let events = until_sending(&mut sub, false).await;
    assert_eq!(
        kinds(&without_patches(events.clone())),
        [
            "session.send_now",
            "session.user_message",
            "session.user_message",
            "session.send_now",
        ]
    );
    assert!(
        events.iter().all(|e| e["data"].get("attention").is_none()),
        "{events:?}"
    );
    assert_eq!(events[0]["data"], json!({"sending": true}));
    assert_eq!(
        data_of(&events, "session.user_message"),
        [
            &json!({"queueId": "p2", "text": "a", "midTurn": true}),
            &json!({"queueId": "p3", "text": "b", "midTurn": true}),
        ]
    );
    assert!(sessions.items(&id).await.unwrap().turn_running);
    until_idle(&mut sub).await;
    tokio::time::sleep(Duration::from_secs(20)).await;
    assert_eq!(send_nows(&fx), [false]);
    assert!(data_of(&ready_now(&mut sub).await, "session.send_now").is_empty());
}

#[tokio::test(start_paused = true)]
async fn send_now_is_forced() {
    let fx = Fixture::new();
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let script = unread_script(json!([]), json!({"sendNow": {"read": false}}));
    let id = with_unread(&fx, &sessions, &mut sub, script, &["a"]).await;
    let (result, took) = timed(&sessions, &id).await;
    assert_eq!(result, Ok(()));
    assert!(about(took, 2), "{took:?}");
    assert_eq!(send_nows(&fx), [false, true]);

    let fx = Fixture::new();
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let script = unread_script(
        json!([]),
        json!({"sendNow": {"reply": "reject", "message": "no"}}),
    );
    let id = with_unread(&fx, &sessions, &mut sub, script, &["a"]).await;
    let (result, took) = timed(&sessions, &id).await;
    assert_eq!(result, Ok(()));
    assert!(about(took, 0), "{took:?}");
    assert_eq!(send_nows(&fx), [false, true]);

    for read in [true, false] {
        let fx = Fixture::new();
        let sessions = fx.open();
        let mut sub = subscribe(&sessions).await;
        let mut steps = vec![
            delay(1000),
            ev("compact_started", json!({"trigger": "auto"})),
            delay(4000),
            ev("compact_ended", json!({"ok": true})),
        ];
        if read {
            steps.push(ev(
                "prompt_taken",
                json!({"promptId": "p2", "midTurn": true}),
            ));
        }
        let script = unread_script(json!(steps), json!({"sendNow": {"read": false}}));
        let id = with_unread(&fx, &sessions, &mut sub, script, &["a"]).await;
        let (result, took) = timed(&sessions, &id).await;
        if read {
            assert_eq!(result, Ok(()));
            assert!(about(took, 5), "{took:?}");
        } else {
            assert!(matches!(result, Err(SessionError::AgentError(_))));
            assert!(about(took, 10), "{took:?}");
        }
        assert_eq!(send_nows(&fx), [false]);
    }
}

#[tokio::test(start_paused = true)]
async fn send_now_gives_up_after_ten_seconds() {
    let fx = Fixture::new();
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let deaf = json!({"sendNow": {"read": false}, "forceSendNow": {"read": false}});
    let id = with_unread(
        &fx,
        &sessions,
        &mut sub,
        unread_script(json!([]), deaf),
        &["a"],
    )
    .await;
    let (result, took) = timed(&sessions, &id).await;
    assert_eq!(
        result,
        Err(SessionError::AgentError(
            "work didn't read it within 10 seconds".into()
        ))
    );
    assert!(about(took, 10), "{took:?}");
    assert_eq!(send_nows(&fx), [false, true]);
    let events = until_sending(&mut sub, false).await;
    assert_eq!(kinds(&events), ["session.send_now", "session.send_now"]);
    assert_eq!(
        queued_json(&sessions, &id).await,
        json!([{"queueId": "p2", "text": "a"}])
    );

    fx.write_script(unread_script(
        json!([]),
        json!({"sendNow": {"read": false}}),
    ));
    let (result, took) = timed(&sessions, &id).await;
    assert_eq!(result, Ok(()));
    assert!(about(took, 2), "{took:?}");
    assert_eq!(send_nows(&fx), [false, true, false, true]);
}

#[tokio::test(start_paused = true)]
async fn send_now_reports_the_refusal() {
    let fx = Fixture::new();
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let script = unread_script(
        json!([]),
        json!({
            "sendNow": {"read": false},
            "forceSendNow": {"reply": "reject", "message": "not now"},
        }),
    );
    let id = with_unread(&fx, &sessions, &mut sub, script, &["a"]).await;
    let (result, took) = timed(&sessions, &id).await;
    assert_eq!(result, Err(SessionError::AgentError("not now".into())));
    assert!(about(took, 2), "{took:?}");
    until_sending(&mut sub, false).await;
    assert_eq!(
        queued_json(&sessions, &id).await,
        json!([{"queueId": "p2", "text": "a"}])
    );
}

#[tokio::test(start_paused = true)]
async fn send_now_with_nothing_unread() {
    let fx = Fixture::new();
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let script = unread_script(json!([]), json!({"interrupt": {"unread": "defer"}}));
    let id = with_unread(&fx, &sessions, &mut sub, script, &[]).await;
    assert_eq!(sessions.send_now(&id).await, Ok(()));
    sessions.prompt(&id, "a", &[]).await.unwrap();
    sessions.interrupt(&id).await.unwrap();
    let mut events = until_idle(&mut sub).await;
    assert_eq!(data_of(&events, "session.prompt_deferred").len(), 1);
    assert_eq!(sessions.send_now(&id).await, Ok(()));
    events.extend(ready_now(&mut sub).await);
    assert!(data_of(&events, "session.send_now").is_empty());
    assert!(send_nows(&fx).is_empty());
}

#[tokio::test(start_paused = true)]
async fn send_now_twice_is_one() {
    let fx = Fixture::new();
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let script = unread_script(json!([]), json!({"sendNow": {"delayMs": 500}}));
    let id = with_unread(&fx, &sessions, &mut sub, script, &["a"]).await;
    let (first, second) = tokio::join!(sessions.send_now(&id), sessions.send_now(&id));
    assert_eq!((first, second), (Ok(()), Ok(())));
    assert_eq!(send_nows(&fx), [false]);
    let events = ready_now(&mut sub).await;
    assert_eq!(data_of(&events, "session.send_now").len(), 2, "{events:?}");

    let script = unread_script(
        json!([]),
        json!({
            "sendNow": {"read": false},
            "forceSendNow": {"reply": "reject", "message": "not now"},
        }),
    );
    let id = with_unread(&fx, &sessions, &mut sub, script, &["a"]).await;
    let (first, second) = tokio::join!(sessions.send_now(&id), sessions.send_now(&id));
    assert_eq!(first, Err(SessionError::AgentError("not now".into())));
    assert_eq!(second, first);
    assert_eq!(send_nows(&fx), [false, false, true]);
}

async fn fed_sending(
    fx: &Fixture,
) -> (
    Sessions,
    Feed,
    Subscription,
    String,
    tokio::task::JoinHandle<Result<(), SessionError>>,
) {
    let (sessions, feed) = Feed::open(fx);
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    feed.put("turn_started", json!({}));
    until_kind(&mut sub, "session.turn_started").await;
    sessions.prompt(&id, "a", &[]).await.unwrap();
    let pressed = spawn_send_now(&sessions, &id);
    until_sending(&mut sub, true).await;
    (sessions, feed, sub, id, pressed)
}

#[tokio::test(start_paused = true)]
async fn send_now_does_not_wait_for_later_prompts() {
    let fx = Fixture::new();
    let (sessions, feed, mut sub, id, pressed) = fed_sending(&fx).await;
    sessions.prompt(&id, "b", &[]).await.unwrap();
    feed.put("prompt_taken", json!({"promptId": "p2", "midTurn": true}));
    assert_eq!(pressed.await.unwrap(), Ok(()));
    until_sending(&mut sub, false).await;
    assert_eq!(
        queued_json(&sessions, &id).await,
        json!([{"queueId": "p3", "text": "b"}])
    );
}

#[tokio::test(start_paused = true)]
async fn stop_wins_over_send_now() {
    let fx = Fixture::new();
    let (sessions, feed, mut sub, id, pressed) = fed_sending(&fx).await;
    tokio::time::sleep(Duration::from_millis(1900)).await;
    assert_eq!(sessions.interrupt(&id).await, Ok(()));
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(!pressed.is_finished());
    feed.put("prompt_dropped", json!({"promptId": "p2", "reason": null}));
    assert_eq!(pressed.await.unwrap(), Ok(()));
    let events = until_sending(&mut sub, false).await;
    assert_eq!(
        kinds(&events),
        ["session.prompt_dropped", "session.send_now"]
    );
    assert_eq!(
        feed.calls(),
        ["prompt go", "add p2 a", "send_now false", "interrupt"]
    );

    let fx = Fixture::new();
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let script = unread_script(
        json!([]),
        json!({
            "sendNow": {"read": false},
            "interrupt": {"reply": "reject", "message": "busy"},
        }),
    );
    let id = with_unread(&fx, &sessions, &mut sub, script, &["a"]).await;
    let pressed = spawn_send_now(&sessions, &id);
    until_sending(&mut sub, true).await;
    assert!(sessions.interrupt(&id).await.is_err());
    assert_eq!(pressed.await.unwrap(), Ok(()));
    assert_eq!(send_nows(&fx), [false, true]);
}

#[tokio::test(start_paused = true)]
async fn send_now_refusals() {
    let fx = Fixture::new();
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;

    let mut script = unread_script(json!([]), json!({}));
    script["live"]["start"]["canSendNow"] = json!(false);
    let id = with_unread(&fx, &sessions, &mut sub, script, &["a"]).await;
    assert_eq!(
        sessions.send_now(&id).await,
        Err(SessionError::SendNowUnsupported)
    );

    let auto = json!([ev("compact_started", json!({"trigger": "auto"}))]);
    let id = with_unread(
        &fx,
        &sessions,
        &mut sub,
        unread_script(auto, json!({})),
        &["a"],
    )
    .await;
    sessions.items(&id).await.unwrap();
    assert_eq!(sessions.send_now(&id).await, Err(SessionError::Compacting));
    let script = unread_script(json!([turn_done()]), json!({"commands": [{"steps": []}]}));
    fx.write_script(script);
    let id = fx.create(&sessions, "go").await;
    until(&mut sub, "session.updated", |e| e["session"] == id.as_str()).await;
    sessions.command(&id, compact(None)).await.unwrap();
    until_kind(&mut sub, "session.compact_started").await;
    sessions.prompt(&id, "a", &[]).await.unwrap();
    assert_eq!(sessions.send_now(&id).await, Err(SessionError::Compacting));
    assert!(send_nows(&fx).is_empty());
    assert!(data_of(&ready_now(&mut sub).await, "session.send_now").is_empty());

    let script = unread_script(json!([]), json!({}));
    let id = with_unread(&fx, &sessions, &mut sub, script, &["a"]).await;
    sessions.command(&id, compact(None)).await.unwrap();
    assert_eq!(sessions.send_now(&id).await, Ok(()));
    assert_eq!(send_nows(&fx), [false]);
}

#[tokio::test(start_paused = true)]
async fn send_now_after_a_compaction_cut_short() {
    let fx = Fixture::new();
    let (sessions, feed) = Feed::open(&fx);
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    feed.put("turn_started", json!({}));
    feed.put("compact_started", json!({"trigger": "auto"}));
    until_kind(&mut sub, "session.compact_started").await;
    sessions.prompt(&id, "a", &[]).await.unwrap();
    assert_eq!(sessions.send_now(&id).await, Err(SessionError::Compacting));
    feed.put("turn_ended", json!({"reason": "done"}));
    until_idle(&mut sub).await;
    let pressed = spawn_send_now(&sessions, &id);
    until_sending(&mut sub, true).await;
    feed.put("turn_started", json!({}));
    feed.put("prompt_taken", json!({"promptId": "p2", "midTurn": false}));
    assert_eq!(pressed.await.unwrap(), Ok(()));
}

#[tokio::test(start_paused = true)]
async fn send_now_and_the_end() {
    for by_user in [false, true] {
        let fx = Fixture::new();
        let (sessions, feed, mut sub, id, pressed) = fed_sending(&fx).await;
        if by_user {
            sessions.end(&id).await.unwrap();
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
        feed.put("exited", json!({"reason": null}));
        assert_eq!(pressed.await.unwrap(), Err(SessionError::SessionEnded));
        let events = without_state(until_ended_raw(&mut sub, &id).await);
        assert_eq!(
            kinds(&events),
            ["session.send_now", "session.prompt_dropped"]
        );
        assert_eq!(events[0]["data"], json!({"sending": false}));
        assert!(!feed.calls().contains(&"send_now true".to_string()));
        assert_eq!(
            sessions.send_now(&id).await,
            Err(SessionError::SessionEnded)
        );
    }
}

fn keep_picture(fx: &Fixture, n: &str) -> String {
    let id = format!("{}.png", n.repeat(32));
    let dir = fx.data.join("attachments");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(&id), "abc").unwrap();
    id
}

fn as_sent(fx: &Fixture, typed: &str, ids: &[&String]) -> String {
    let paths: Vec<_> = ids
        .iter()
        .map(|id| fx.data.join("attachments").join(id))
        .collect();
    hub_agent_base::session::with_pictures(typed, &paths)
}

#[tokio::test(start_paused = true)]
async fn a_prompt_with_pictures() {
    let fx = Fixture::new();
    fx.write_script(live(json!({}), json!({})));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "").await;
    let (a, b) = (keep_picture(&fx, "0a"), keep_picture(&fx, "0b"));
    let path = fx.data.join("attachments").join(&a);
    let long_ago = std::time::SystemTime::now() - Duration::from_secs(20 * 86_400);
    let file = std::fs::File::options().write(true).open(&path).unwrap();
    file.set_modified(long_ago).unwrap();
    drop(file);

    let sent = sessions.prompt(&id, " \n", std::slice::from_ref(&a)).await;
    assert_eq!(sent, Ok("p1".into()));
    let mut events = until_idle(&mut sub).await;
    events.extend(until_idle(&mut sub).await);
    assert_eq!(
        data_of(&events, "session.prompt_queued"),
        [&json!({"queueId": "p1", "text": "", "pictures": [a]})]
    );
    assert_eq!(
        data_of(&events, "session.user_message"),
        [&json!({"queueId": "p1", "text": "", "pictures": [a]})]
    );
    let view = sessions.items(&id).await.unwrap();
    assert_eq!(view.session.title, "Picture");
    let touched = std::fs::metadata(&path).unwrap().modified().unwrap();
    assert!(touched > long_ago + Duration::from_secs(86_400));

    let both = [b.clone(), a.clone()];
    sessions.prompt(&id, "Compare\nthem", &both).await.unwrap();
    let events = until_idle(&mut sub).await;
    assert_eq!(
        data_of(&events, "session.user_message"),
        [&json!({"queueId": "p2", "text": "Compare\nthem", "pictures": both})]
    );
    let view = sessions.items(&id).await.unwrap();
    assert_eq!(view.session.title, "Picture");
    let users: Vec<Value> = items_json(&view)
        .into_iter()
        .filter(|item| item["type"] == "user")
        .collect();
    assert_eq!(
        users,
        [
            json!({"type": "user", "text": "", "pictures": [a]}),
            json!({"type": "user", "text": "Compare\nthem", "pictures": both}),
        ]
    );
    let to_agent: Vec<Value> = fx
        .driver
        .calls()
        .iter()
        .map(|call| serde_json::to_value(call).unwrap())
        .filter(|call| call["call"] == "prompt")
        .map(|call| json!([call["text"], call["pictures"]]))
        .collect();
    let picture = json!({"mediaType": "image/png", "base64Len": 4});
    assert_eq!(
        to_agent,
        [
            json!([as_sent(&fx, "", &[&a]), [picture]]),
            json!([as_sent(&fx, "Compare\nthem", &[&b, &a]), [picture, picture]]),
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn a_first_prompt_with_files_gives_a_title_without_paths() {
    let files = "[File: C:\\app\\log [v2].txt]\n[File: C:\\app\\app.log]";
    let long = format!("[File: /{}/app.log]", "folder/".repeat(40));
    for (text, title) in [
        (format!("Why does it fail?\n\n{files}"), "Why does it fail?"),
        (files.to_string(), "log [v2].txt"),
        (long, "app.log"),
    ] {
        for with_picture in [false, true] {
            let fx = Fixture::new();
            fx.write_script(live(json!({}), json!({})));
            let sessions = fx.open();
            let pictures: Vec<String> = with_picture
                .then(|| keep_picture(&fx, "0a"))
                .into_iter()
                .collect();
            let id = fx.create(&sessions, "").await;
            sessions.prompt(&id, &text, &pictures).await.unwrap();
            let view = sessions.items(&id).await.unwrap();
            assert_eq!(view.session.title, title, "{text}");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_prompt_with_wrong_pictures_is_refused() {
    let fx = Fixture::new();
    fx.write_script(live(json!({}), json!({})));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "").await;
    ready_now(&mut sub).await;
    let kept: Vec<String> = ["01", "02", "03", "04", "05", "06"]
        .iter()
        .map(|n| keep_picture(&fx, n))
        .collect();
    let gone = format!("{}.png", "0f".repeat(32));
    let one = kept[0].clone();
    for (pictures, error) in [
        (kept.clone(), SessionError::BadPictures),
        (vec![one.clone(), one.clone()], SessionError::BadPictures),
        (
            vec![one.clone(), "../hub.db".to_string()],
            SessionError::BadPictures,
        ),
        (vec![String::new()], SessionError::BadPictures),
        (vec![one, gone], SessionError::PictureGone),
    ] {
        let refused = sessions.prompt(&id, "hi", &pictures).await;
        assert_eq!(refused, Err(error), "{pictures:?}");
    }
    assert_eq!(
        sessions.prompt(&id, " ", &[]).await,
        Err(SessionError::EmptyPrompt)
    );
    assert_eq!(kinds(&ready_now(&mut sub).await), Vec::<&str>::new());
    assert!(prompts_sent(&fx).is_empty());
    assert_eq!(queued_json(&sessions, &id).await, json!([]));
    assert_eq!(
        sessions.prompt(&id, "five", &kept[..5]).await,
        Ok("p1".into())
    );
}

#[tokio::test(start_paused = true)]
async fn pictures_stay_with_a_prompt_the_agent_has_not_read() {
    let fx = Fixture::new();
    let mut script = live(json!({}), on_prompt(json!([delay(1000)])));
    script["live"]["addPrompts"] = json!([{"match": "now", "steps": []}, {"read": "never"}]);
    fx.write_script(script.clone());
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    until_kind(&mut sub, "session.turn_started").await;
    let picture = keep_picture(&fx, "0a");
    let pictures = std::slice::from_ref(&picture);

    sessions.prompt(&id, "later", pictures).await.unwrap();
    assert_eq!(
        prompts_added(&fx),
        pairs(&[("p2", as_sent(&fx, "later", &[&picture]).as_str())])
    );
    assert_eq!(
        queued_json(&sessions, &id).await,
        json!([{"queueId": "p2", "text": "later", "pictures": pictures}])
    );
    sessions.interrupt(&id).await.unwrap();
    until_idle(&mut sub).await;
    let users = async || -> Vec<Value> {
        items_json(&sessions.items(&id).await.unwrap())
            .into_iter()
            .filter(|item| item["type"] == "user")
            .collect()
    };
    assert_eq!(
        users().await[1..],
        [json!({"type": "user", "text": "later", "sent": false, "pictures": pictures})]
    );

    sessions.prompt(&id, "go on", &[]).await.unwrap();
    until_kind(&mut sub, "session.turn_started").await;
    sessions.prompt(&id, "now", pictures).await.unwrap();
    let events = until_kind(&mut sub, "session.user_message").await;
    assert_eq!(
        events.last().unwrap()["data"],
        json!({"queueId": "p4", "text": "now", "midTurn": true, "pictures": pictures})
    );
    assert_eq!(
        users().await[3..],
        [json!({"type": "user", "text": "now", "midTurn": true, "pictures": pictures})]
    );

    script["live"]["interrupt"] = json!({"unread": "defer"});
    fx.write_script(script);
    sessions.prompt(&id, "deferred", pictures).await.unwrap();
    sessions.interrupt(&id).await.unwrap();
    until_idle(&mut sub).await;
    assert_eq!(
        queued_json(&sessions, &id).await,
        json!([{"queueId": "p5", "text": "deferred", "pictures": pictures, "deferred": true}])
    );
    sessions.prompt(&id, "next", &[]).await.unwrap();
    let events = until(&mut sub, "session.user_message", |e| {
        e["data"]["queueId"] == "p6"
    })
    .await;
    assert_eq!(
        data_of(&events, "session.user_message"),
        [
            &json!({"queueId": "p5", "text": "deferred", "pictures": pictures}),
            &json!({"queueId": "p6", "text": "next"}),
        ]
    );
}

struct Noting {
    script: Arc<hub_agent_base::session::script::ScriptDriver>,
    starts: Mutex<Vec<StartSpec>>,
}

#[async_trait::async_trait]
impl SessionDriver for Noting {
    async fn history(
        &self,
        ctx: AgentCtx<'_>,
        agent_session_id: &str,
        cwd: &std::path::Path,
    ) -> Result<Transcript, DriverError> {
        self.script.history(ctx, agent_session_id, cwd).await
    }

    async fn list_existing(
        &self,
        ctx: AgentCtx<'_>,
        cwd: &std::path::Path,
    ) -> Result<Vec<ExistingSession>, DriverError> {
        self.script.list_existing(ctx, cwd).await
    }

    async fn start(
        &self,
        ctx: AgentCtx<'_>,
        spec: StartSpec,
    ) -> Result<Box<dyn LiveSession>, DriverError> {
        self.starts.lock().unwrap().push(spec.clone());
        self.script.start(ctx, spec).await
    }
}

fn noting(fx: &Fixture) -> (Sessions, Arc<Noting>) {
    let driver = Arc::new(Noting {
        script: fx.driver.clone(),
        starts: Mutex::default(),
    });
    (fx.open_with(Some(fx.env()), driver.clone()), driver)
}

#[tokio::test(start_paused = true)]
async fn an_agent_starts_with_its_variables_of_that_moment() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "a", START);
    fx.write_script(resumable(0, &[S1]));
    let (sessions, driver) = noting(&fx);
    let put = |name: &str, agent: Option<&str>, value: &str| {
        fx.conn()
            .execute(
                "INSERT INTO agent_variables (name, agent_id, value) VALUES (?1, ?2, ?3)",
                (name, agent, value),
            )
            .unwrap();
    };
    fx.create(&sessions, "").await;
    put("X", None, "shared");
    put("X", Some(&fx.off.id), "of another");
    fx.create(&sessions, "").await;
    put("X", Some(&fx.ok.id), "own");
    put("Y", None, "y");
    sessions.resume("01A", None).await.unwrap();

    let starts = driver.starts.lock().unwrap();
    let given: Vec<Vec<(&str, &str)>> = starts
        .iter()
        .map(|spec| {
            let all = spec.variables.0.iter();
            all.map(|(n, v)| (n.as_str(), v.as_str()))
                .filter(|(name, _)| *name != "ALWEICE_HUB_SESSION")
                .collect()
        })
        .collect();
    assert_eq!(
        given,
        [
            vec![],
            vec![("X", "shared")],
            vec![("X", "own"), ("Y", "y")]
        ]
    );
    assert_eq!(starts[2].resume.as_deref(), Some(S1));
}

#[tokio::test]
async fn the_variables_of_an_agent_are_told_without_those_of_a_session() {
    let fx = Fixture::new();
    let sessions = fx.open();
    for (name, agent) in [("X", None), ("Y", Some(&fx.ok.id)), ("Z", Some(&fx.off.id))] {
        fx.conn()
            .execute(
                "INSERT INTO agent_variables (name, agent_id, value) VALUES (?1, ?2, 'v')",
                (name, agent),
            )
            .unwrap();
    }
    let told = sessions.variables_of(&fx.ok.id).await.unwrap();
    let names: Vec<&String> = told.0.keys().collect();
    assert_eq!(names, ["X", "Y"]);

    fx.conn().execute("DROP TABLE agent_variables", []).unwrap();
    let why = "Couldn't read this agent's variables: no such table: agent_variables";
    assert_eq!(sessions.variables_of(&fx.ok.id).await, Err(why.to_string()));
}

#[tokio::test(start_paused = true)]
async fn the_agent_knows_its_hub() {
    let fx = Fixture::new();
    fx.write_script(live(json!({}), json!({})));
    let (sessions, driver) = noting(&fx);
    for name in ["ALWEICE_HUB_SESSION", "alweice_hub_session"] {
        fx.conn()
            .execute(
                "INSERT INTO agent_variables (name, agent_id, value) VALUES (?1, NULL, 'mine')",
                [name],
            )
            .unwrap();
    }
    fx.create(&sessions, "").await;

    let starts = driver.starts.lock().unwrap();
    let mut given = starts[0].variables.0.clone();
    let folder = given.remove("ALWEICE_HUB_SESSION");
    assert_eq!(folder.as_deref(), fx.data.to_str());
    let is_another = given.contains_key("alweice_hub_session");
    assert_eq!(is_another, !cfg!(windows));
}

#[tokio::test(start_paused = true)]
async fn an_agent_whose_variables_cannot_be_read_does_not_start() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "a", START);
    fx.write_script(resumable(0, &[S1]));
    let (sessions, driver) = noting(&fx);
    fx.conn().execute("DROP TABLE agent_variables", []).unwrap();
    let why = "Couldn't read this agent's variables: no such table: agent_variables";
    for result in [
        sessions.create(&fx.ok.id, &fx.work_str(), "hi").await,
        sessions.resume("01A", None).await,
    ] {
        let Err(SessionError::AgentStartFailed(reason)) = result else {
            panic!("{result:?}");
        };
        assert!(reason.starts_with(why), "{reason}");
    }
    assert!(driver.starts.lock().unwrap().is_empty());
    assert_eq!(fx.rows().len(), 1);
}

fn question(tool: &str) -> ToolQuestion {
    ToolQuestion {
        call: CallId::new(),
        tool: tool.to_string(),
        title: format!("Jira: {tool}"),
        args: json!({"key": "A-1"}),
    }
}

fn ask(sessions: &Sessions, id: &str, tool: &str) -> JoinHandle<Answered> {
    let (sessions, id, question) = (sessions.clone(), id.to_string(), question(tool));
    tokio::spawn(async move { sessions.ask_user(&id, question).await })
}

pub(crate) async fn asked(sub: &mut Subscription) -> String {
    let events = until_kind(sub, "session.request").await;
    let id = &events.last().unwrap()["data"]["requestId"];
    id.as_str().unwrap().to_string()
}

pub(crate) async fn closed(sub: &mut Subscription, request_id: &str) -> Value {
    let events = until(sub, "session.request_closed", |e| {
        e["data"]["requestId"] == request_id
    })
    .await;
    let data = &events.last().unwrap()["data"];
    assert!(data.get("by").is_none(), "{data}");
    json!([data["outcome"], data["label"]])
}

pub(crate) async fn pending(sessions: &Sessions, id: &str) -> Vec<String> {
    let view = sessions.items(id).await.unwrap();
    view.pending.into_iter().map(|r| r.request_id).collect()
}

async fn in_a_turn(fx: &Fixture) -> (Sessions, Feed, Subscription, String) {
    let (sessions, feed) = Feed::open(fx);
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    feed.put("turn_started", json!({}));
    until_kind(&mut sub, "session.turn_started").await;
    (sessions, feed, sub, id)
}

#[tokio::test(start_paused = true)]
async fn the_hub_asks_in_the_session() {
    let fx = Fixture::new();
    fx.write_script(live(json!({}), on_prompt(json!([]))));
    let (tx, mut notices) = tokio::sync::mpsc::unbounded_channel();
    let sessions = fx.open().with_notices(tx);
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    until_kind(&mut sub, "session.turn_started").await;
    let _first = ask(&sessions, &id, "Add comment");
    let events = until(&mut sub, "session.state", |e| {
        e["data"]["state"] == "waiting"
    })
    .await;
    let request = json!({
        "requestId": "g1-hub-1",
        "kind": "permission",
        "title": "Jira: Add comment",
        "body": "```json\n{\n  \"key\": \"A-1\"\n}\n```",
        "options": [
            {"id": "allow", "label": "Allow once", "role": "once"},
            {"id": "allow_session", "label": "Allow for this conversation", "role": "always"},
            {"id": "deny", "label": "Deny"},
        ],
    });
    assert_eq!(data_of(&events, "session.request"), [&request]);
    let _second = ask(&sessions, &id, "Edit");
    assert_eq!(asked(&mut sub).await, "g1-hub-2");
    let view = sessions.items(&id).await.unwrap();
    assert_eq!(serde_json::to_value(&view.pending[0]).unwrap(), request);
    assert_eq!(view.pending.len(), 2);
    assert_eq!(view.session.state, SessionState::Waiting);
    assert_eq!(notices.try_recv().unwrap().kind, NoticeKind::NeedsYou);
    assert!(notices.try_recv().is_err());
}

#[tokio::test(start_paused = true)]
async fn each_answer() {
    let fx = Fixture::new();
    fx.write_script(live(json!({}), on_prompt(json!([]))));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    for (option, answer, label) in [
        ("allow", Answered::Once, "Allow once"),
        (
            "allow_session",
            Answered::Session,
            "Allow for this conversation",
        ),
        ("deny", Answered::Denied, "Deny"),
    ] {
        let waiting = ask(&sessions, &id, "Edit");
        let request = asked(&mut sub).await;
        sessions.answer(&id, &request, allow(option)).await.unwrap();
        assert_eq!(waiting.await.unwrap(), answer);
        assert_eq!(closed(&mut sub, &request).await, json!(["answered", label]));
        assert!(pending(&sessions, &id).await.is_empty());
        let items = sessions.items(&id).await.unwrap().items;
        let item = Item::Request {
            kind: hub_agent_base::session::RequestKind::Permission,
            title: "Jira: Edit".into(),
            label: Some(label.into()),
            by: None,
        };
        assert_eq!(items.last(), Some(&item));
    }
    let answers = count_calls(&fx, |c| matches!(c, ScriptCall::Answer { .. }));
    assert_eq!(answers, 0);
    let state = sessions.items(&id).await.unwrap().session.state;
    assert_eq!(state, SessionState::Running);
}

#[tokio::test(start_paused = true)]
async fn a_reply_is_a_no() {
    let fx = Fixture::new();
    fx.write_script(live(json!({}), on_prompt(json!([]))));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    let waiting = ask(&sessions, &id, "Edit");
    let request = asked(&mut sub).await;
    sessions.reply(&id, &request, "Not that one").await.unwrap();
    assert_eq!(waiting.await.unwrap(), Answered::Denied);
    let how = closed(&mut sub, &request).await;
    assert_eq!(how, json!(["answered", "Replied"]));
    assert_eq!(prompts_added(&fx), pairs(&[("p2", "Not that one")]));
    let refusals = count_calls(&fx, |c| matches!(c, ScriptCall::Refuse { .. }));
    assert_eq!(refusals, 0);
}

#[tokio::test(start_paused = true)]
async fn answered_once() {
    let fx = Fixture::new();
    let (sessions, _feed, mut sub, id) = in_a_turn(&fx).await;
    let waiting = ask(&sessions, &id, "Edit");
    let request = asked(&mut sub).await;
    let bad = sessions.answer(&id, &request, allow("always")).await;
    assert_eq!(bad, Err(SessionError::BadAnswer));
    assert_eq!(pending(&sessions, &id).await, [request.as_str()]);
    sessions
        .answer(&id, &request, allow("allow"))
        .await
        .unwrap();
    let again = sessions.answer(&id, &request, allow("deny")).await;
    assert_eq!(again, Err(SessionError::AlreadyAnswered));
    let again = sessions.reply(&id, &request, "No").await;
    assert_eq!(again, Err(SessionError::AlreadyAnswered));
    assert_eq!(waiting.await.unwrap(), Answered::Once);
}

#[tokio::test(start_paused = true)]
async fn a_question_that_is_over() {
    let fx = Fixture::new();
    let (sessions, feed, mut sub, id) = in_a_turn(&fx).await;
    let cancelled = json!(["cancelled", null]);

    feed.put("background", json!({"items": [bg_item("a", 1)]}));
    let waiting = ask(&sessions, &id, "Edit");
    let request = asked(&mut sub).await;
    feed.put("turn_ended", json!({"reason": "interrupted"}));
    assert_eq!(closed(&mut sub, &request).await, cancelled);
    assert_eq!(waiting.await.unwrap(), Answered::Gone);

    let waiting = ask(&sessions, &id, "Edit");
    let request = asked(&mut sub).await;
    waiting.abort();
    assert_eq!(closed(&mut sub, &request).await, cancelled);
    assert!(pending(&sessions, &id).await.is_empty());

    let waiting = ask(&sessions, &id, "Edit");
    let request = asked(&mut sub).await;
    feed.put("exited", json!({"reason": null}));
    assert_eq!(closed(&mut sub, &request).await, cancelled);
    assert_eq!(waiting.await.unwrap(), Answered::Gone);
    until_ended(&mut sub, &id).await;
    let late = ask(&sessions, &id, "Edit");
    assert_eq!(late.await.unwrap(), Answered::Gone);
}

#[tokio::test(start_paused = true)]
async fn a_background_agent_goes_on_waiting() {
    let fx = Fixture::new();
    let (sessions, feed, mut sub, id) = in_a_turn(&fx).await;
    let waiting = ask(&sessions, &id, "Edit");
    let request = asked(&mut sub).await;
    feed.put("turn_ended", json!({"reason": "done"}));
    let how = closed(&mut sub, &request).await;
    assert_eq!(how, json!(["cancelled", null]));
    assert_eq!(waiting.await.unwrap(), Answered::Gone);

    for reason in [
        json!({"reason": "done"}),
        json!({"reason": "error", "message": "x"}),
    ] {
        feed.put("turn_started", json!({}));
        feed.put("background", json!({"items": [bg_item("a", 1)]}));
        let waiting = ask(&sessions, &id, "Edit");
        let request = asked(&mut sub).await;
        feed.put("turn_ended", reason);
        until_kind(&mut sub, "session.turn_ended").await;
        assert_eq!(pending(&sessions, &id).await, [request.as_str()]);
        let state = sessions.items(&id).await.unwrap().session.state;
        assert_eq!(state, SessionState::Waiting);
        sessions
            .answer(&id, &request, allow("allow"))
            .await
            .unwrap();
        assert_eq!(waiting.await.unwrap(), Answered::Once);
    }
}

#[tokio::test(start_paused = true)]
async fn beside_a_question_of_the_agent() {
    let fx = Fixture::new();
    let (sessions, feed, mut sub, id) = in_a_turn(&fx).await;
    feed.put("background", json!({"items": [bg_item("a", 1)]}));
    let of_agent = |id: &str| request(id)["data"].clone();
    feed.put("request", of_agent("q1"));
    assert_eq!(asked(&mut sub).await, "g1-q1");
    let waiting = ask(&sessions, &id, "Edit");
    let of_hub = asked(&mut sub).await;
    sessions.answer(&id, &of_hub, allow("deny")).await.unwrap();
    assert_eq!(waiting.await.unwrap(), Answered::Denied);
    assert_eq!(pending(&sessions, &id).await, ["g1-q1"]);

    let waiting = ask(&sessions, &id, "Edit");
    let of_hub = asked(&mut sub).await;
    sessions.answer(&id, "g1-q1", allow("allow")).await.unwrap();
    feed.put("turn_ended", json!({"reason": "done"}));
    let how = closed(&mut sub, "g1-q1").await;
    assert_eq!(how, json!(["cancelled", null]));
    assert_eq!(pending(&sessions, &id).await, [of_hub.as_str()]);
    sessions.answer(&id, &of_hub, allow("allow")).await.unwrap();
    assert_eq!(waiting.await.unwrap(), Answered::Once);
}

#[tokio::test(start_paused = true)]
async fn an_update_names_the_owner_of_the_moment_it_is_sent() {
    let fx = Fixture::new();
    fx.write_script(live(json!({}), json!({})));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "").await;
    let mut view = listed(sessions.list().await.unwrap().0, &id);
    let owner = view.owner.replace("the one before".into());
    assert!(owner.is_some());
    sessions.publish_updated(&mut view);
    let events = until_kind(&mut sub, "session.updated").await;
    assert_eq!(events.last().unwrap()["data"]["owner"], json!(owner));
}

#[test]
fn a_session_deleted_while_its_resume_reads_it_does_not_start() {
    let one_db_call_at_a_time = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(1)
        .build()
        .unwrap();
    one_db_call_at_a_time.block_on(async {
        let fx = Fixture::new();
        fx.add_row("01A", &fx.ok, S1, "old", START);
        fx.write_script(resumable(0, &[S1]));
        let sessions = fx.open();
        let mut resume = Box::pin(sessions.resume_now("01A", &Caller::Here, WhilePaused::Start));
        tokio::select! {
            biased;
            _ = &mut resume => panic!("resumed at once"),
            () = std::future::ready(()) => {}
        }
        sessions.delete("01A").await.unwrap();
        let resumed = resume.await.map(|(view, _)| view);
        assert_eq!(resumed, Err(SessionError::SessionNotFound));
        assert_eq!(starts(&fx), 0);
    });
}

#[derive(Default)]
struct ProjectsPlugins {
    given: Mutex<Option<Result<PluginSwitches, String>>>,
    asked: Mutex<Vec<(String, PathBuf)>>,
}

#[async_trait]
impl LaunchPlugins for ProjectsPlugins {
    async fn for_launch(&self, agent: &str, cwd: &Path) -> Result<Option<PluginSwitches>, String> {
        let asked = (agent.to_string(), cwd.to_path_buf());
        self.asked.lock().unwrap().push(asked);
        self.given.lock().unwrap().clone().transpose()
    }
}

impl ProjectsPlugins {
    fn give(&self, on: bool) -> PluginSwitches {
        let plugins = PluginSwitches {
            market: "alweice-hub-test".into(),
            hub: "01H".into(),
            folders: "projects".into(),
            switches: BTreeMap::from([("jira".to_string(), on)]),
        };
        *self.given.lock().unwrap() = Some(Ok(plugins.clone()));
        plugins
    }
}

fn last_start(fx: &Fixture) -> ScriptCall {
    let calls = fx.driver.calls().into_iter().rev();
    let mut starts = calls.filter(|c| matches!(c, ScriptCall::Start { .. }));
    starts.next().unwrap()
}

#[tokio::test]
async fn every_start_gets_the_projects_plugins() {
    let fx = Fixture::new();
    fx.write_script(live(json!({}), json!({})));
    let sessions = fx.open();
    let plugins = Arc::new(ProjectsPlugins::default());
    sessions.set_launch_plugins(plugins.clone());
    let started = |resume: Option<&str>, given: Option<&PluginSwitches>| ScriptCall::Start {
        cwd: fx.work.clone(),
        resume: resume.map(str::to_string),
        dir: None,
        agent_mcp: None,
        plugins: given.map(|given| Box::new(given.into())),
    };
    let id = fx.create(&sessions, "").await;
    assert_eq!(last_start(&fx), started(None, None));
    assert_eq!(sessions.switches_of(&id), Some(BTreeMap::new()));
    end_now(&sessions, &id).await;
    assert_eq!(sessions.switches_of(&id), None);

    let mut script = live(json!({}), json!({}));
    script["history"] = json!({ AS: { "items": history_items() } });
    fx.write_script(script);
    for on in [false, true] {
        let given = plugins.give(on);
        sessions.resume(&id, None).await.unwrap();
        assert_eq!(last_start(&fx), started(Some(AS), Some(&given)));
        assert_eq!(sessions.switches_of(&id), Some(given.switches));
        end_now(&sessions, &id).await;
    }
    let asked = (fx.ok.id.clone(), fx.work.clone());
    assert_eq!(*plugins.asked.lock().unwrap(), vec![asked; 3]);
}

#[tokio::test]
async fn nothing_starts_without_the_projects_plugins() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "a", START);
    fx.write_script(resumable(0, &[S1]));
    let sessions = fx.open();
    let plugins = Arc::new(ProjectsPlugins::default());
    sessions.set_launch_plugins(plugins.clone());
    *plugins.given.lock().unwrap() = Some(Err("no such table".into()));
    let before = fx.rows();
    let why = "Couldn't apply this project's plugins: no such table";
    let refused = Err(SessionError::AgentStartFailed(why.into()));
    let work = fx.work_str();
    assert_eq!(sessions.create(&fx.ok.id, &work, "").await, refused);
    assert_eq!(sessions.resume("01A", None).await, refused);
    let (listed, _) = sessions.list().await.unwrap();
    let states: Vec<_> = listed.iter().map(|view| (&*view.id, view.state)).collect();
    assert_eq!(states, [("01A", SessionState::Ended)]);
    assert_eq!(fx.rows(), before);
    assert_eq!(starts(&fx), 0);
}

#[tokio::test(start_paused = true)]
async fn every_start_has_the_list_its_hub_gave() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "a", START);
    fx.write_script(resumable(0, &[S1]));
    let (sessions, agent_mcp) =
        open_with_agent_mcp(&fx, vec![std::sync::Arc::new(DraftTool(true))]);
    let lists = std::sync::Arc::new(crate::sessions::returns::tests::ToolsOfAList::default());
    agent_mcp.set_source(lists.clone());
    let mut sub = subscribe(&sessions).await;
    let with = |list: Option<&str>| Caller::Elsewhere {
        launch: None,
        tools: list.map(str::to_string),
    };
    let (agent, folder) = (fx.ok.id.clone(), fx.work_str());
    let started = sessions.create_as(&agent, &folder, "", with(Some("one")));
    started.await.unwrap();
    let resumed = sessions.resume_as("01A", None, with(Some("two")));
    resumed.await.unwrap();
    sessions.end("01A").await.unwrap();
    until_ended(&mut sub, "01A").await;
    let from = hub_agent_base::session::MailFrom {
        session: "01B".to_string(),
        title: String::new(),
        agent: String::new(),
        machine: String::new(),
    };
    let mail = hub_agent_base::session::Mail::new(from, "hi".to_string());
    let delivered = sessions.deliver_as("01A", mail, with(Some("three")));
    delivered.await.0.unwrap();
    let without = sessions.create_as(&agent, &folder, "", with(None));
    without.await.unwrap();
    let given = lists.asked.lock().unwrap().clone();
    let expected = [Some("one"), Some("two"), Some("three"), None];
    assert_eq!(given, expected.map(|list| list.map(str::to_string)));
}

#[tokio::test(start_paused = true)]
async fn items_tell_about_send_now() {
    let fx = Fixture::new();
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let told = async |id: &str| {
        let view = serde_json::to_value(sessions.items(id).await.unwrap()).unwrap();
        (view["sendingNow"].clone(), view["canSendNow"].clone())
    };
    let mut cannot = unread_script(json!([]), json!({}));
    cannot["live"]["start"]["canSendNow"] = json!(false);
    let id = with_unread(&fx, &sessions, &mut sub, cannot, &["more"]).await;
    assert_eq!(told(&id).await, (json!(false), json!(false)));

    let slow = json!({"sendNow": {"reply": "hang"}, "forceSendNow": {"reply": "hang"}});
    let slow = unread_script(json!([]), slow);
    let id = with_unread(&fx, &sessions, &mut sub, slow, &["more"]).await;
    assert_eq!(told(&id).await, (json!(false), json!(true)));
    let pressed = spawn_send_now(&sessions, &id);
    until_sending(&mut sub, true).await;
    assert_eq!(told(&id).await, (json!(true), json!(true)));
    sessions.end(&id).await.unwrap();
    assert_eq!(pressed.await.unwrap(), Err(SessionError::SessionEnded));
    until_ended(&mut sub, &id).await;
    assert_eq!(told(&id).await, (json!(false), json!(false)));
}

#[tokio::test(start_paused = true)]
async fn a_reply_to_the_agents_own_request() {
    let fx = Fixture::new();
    fx.write_script(live(json!({}), on_prompt(json!([request("q1")]))));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    until(&mut sub, "session.state", |e| {
        e["data"]["state"] == "waiting"
    })
    .await;
    let refused = async |request: &str, text: &str| {
        let e = sessions.reply(&id, request, text).await.unwrap_err();
        (e.status().as_u16(), e.code(), e.to_string())
    };
    let refusals = || -> Vec<(String, String)> {
        let calls = fx.driver.calls().into_iter();
        let refusal = calls.filter_map(|c| match c {
            ScriptCall::Refuse {
                request_id, words, ..
            } => Some((request_id, words)),
            _ => None,
        });
        refusal.collect()
    };
    let empty = (400, "EMPTY_PROMPT", "Type a message first.".to_string());
    assert_eq!(refused("g1-q1", " \n").await, empty);
    let unknown = (404, "REQUEST_NOT_FOUND", "Request not found.".to_string());
    assert_eq!(refused("g1-q9", "Why?").await, unknown);
    assert!(prompts_added(&fx).is_empty() && refusals().is_empty());

    let mut rest = on_prompt(json!([]));
    rest["addPrompts"] = json!([{"error": {"kind": "rejected", "message": "busy"}}]);
    fx.write_script(live(json!({}), rest));
    let busy = (424, "AGENT_REJECTED", "busy".to_string());
    assert_eq!(refused("g1-q1", "Why?").await, busy);
    assert_eq!(pending(&sessions, &id).await, ["g1-q1"]);
    assert!(refusals().is_empty());

    fx.write_script(live(json!({}), json!({})));
    let before = fx.driver.calls().len();
    sessions.reply(&id, "g1-q1", " Why? ").await.unwrap();
    let calls = fx.driver.calls();
    let [
        ScriptCall::AddPrompt { text, .. },
        ScriptCall::Refuse {
            request_id, words, ..
        },
    ] = &calls[before..]
    else {
        panic!("{:?}", &calls[before..]);
    };
    assert_eq!((&**text, &**words), (" Why? ", " Why? "));
    assert_eq!(request_id, "q1");
    let events = until(&mut sub, "session.user_message", |e| {
        e["data"]["text"] == " Why? "
    })
    .await;
    let closed = data_of(&events, "session.request_closed");
    assert_eq!(closed[0]["label"], "Replied");
    let items = sessions.items(&id).await.unwrap();
    let items = serde_json::to_value(items.items).unwrap();
    let items = items.as_array().unwrap();
    let has = |pick: &dyn Fn(&Value) -> bool| items.iter().any(pick);
    assert!(has(&|i| i["type"] == "request" && i["label"] == "Replied"));
    assert!(has(&|i| i["type"] == "user"
        && i["text"] == " Why? "
        && i["sent"] != false));
    assert!(pending(&sessions, &id).await.is_empty());

    let answered = (409, "ALREADY_ANSWERED", "Already answered.".to_string());
    assert_eq!(refused("g1-q1", "Why?").await, answered);
    let again = sessions.answer(&id, "g1-q1", allow("allow")).await;
    assert_eq!(again, Err(SessionError::AlreadyAnswered));
    assert_eq!(fx.driver.calls().len(), calls.len());
}
