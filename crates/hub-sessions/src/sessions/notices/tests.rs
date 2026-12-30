//! The notices (PRD-25 I9). "No notice" is shown with a separator, never by waiting: after
//! what must give none, something that gives one (another session's `Done`), and that one is
//! the next notice.

use std::time::Duration;

use hub_agent_base::session::Answer;
use serde_json::{Value, json};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

use crate::sessions::live::tests::{
    background, bg_item, delay, ev, exited, live, on_prompt, request, subscribe, turn_done, until,
    until_ended, until_kind,
};
use crate::sessions::tests::{Fixture, S1, START};
use crate::sessions::{Attention, Notice, NoticeKind, Sessions, Subscription};

/// How long a test waits for a notice before it fails (the clock is paused: it advances only
/// when every task waits).
const WAIT: Duration = Duration::from_secs(600);

/// A script whose sessions each get a new agent id, with these prompt rules.
fn script(rules: Value) -> Value {
    live(json!({"agentSessionId": null}), rules)
}

fn error_end() -> Value {
    ev("turn_ended", json!({"reason": "error", "message": "boom"}))
}

/// The fixture's sessions, giving their notices to the receiver returned.
fn open(fx: &Fixture) -> (Sessions, UnboundedReceiver<Notice>) {
    let (tx, rx) = unbounded_channel();
    (fx.open().with_notices(tx), rx)
}

/// The next notice; fails the test when none comes.
async fn next(rx: &mut UnboundedReceiver<Notice>) -> Notice {
    tokio::time::timeout(WAIT, rx.recv())
        .await
        .expect("no notice came")
        .expect("the sessions are gone")
}

fn notice(id: &str, kind: NoticeKind) -> Notice {
    Notice {
        session: id.to_string(),
        kind,
        owner: Some("self".to_string()),
    }
}

/// The next `session.patch` of session `id` that carries `attention`: its value.
async fn attention_patch(sub: &mut Subscription, id: &str) -> Value {
    let events = until(sub, "session.patch", |e| {
        e["session"] == id && e["data"].get("attention").is_some()
    })
    .await;
    events.last().unwrap()["data"].clone()
}

async fn attention_of(sessions: &Sessions, id: &str) -> Option<Attention> {
    let (views, _) = sessions.list().await.unwrap();
    views.into_iter().find(|v| v.id == id).unwrap().attention
}

/// The separator: a new session whose turn ends well (a prompt matching no other rule of the
/// tests' scripts) gives `Done`, and it is the next notice.
async fn separator(fx: &Fixture, sessions: &Sessions, rx: &mut UnboundedReceiver<Notice>) {
    let other = fx.create(sessions, "separator").await;
    assert_eq!(next(rx).await, notice(&other, NoticeKind::Done));
}

#[tokio::test(start_paused = true)]
async fn a_done_turn_tells_done() {
    let fx = Fixture::new();
    fx.write_script(script(on_prompt(json!([turn_done()]))));
    let (sessions, mut rx) = open(&fx);
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    assert_eq!(next(&mut rx).await, notice(&id, NoticeKind::Done));
    assert_eq!(
        attention_patch(&mut sub, &id).await,
        json!({"attention": "done"})
    );
}

#[tokio::test(start_paused = true)]
async fn done_again_unseen_is_quiet() {
    let fx = Fixture::new();
    fx.write_script(script(on_prompt(json!([turn_done()]))));
    let (sessions, mut rx) = open(&fx);
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    assert_eq!(next(&mut rx).await, notice(&id, NoticeKind::Done));
    attention_patch(&mut sub, &id).await;

    // A `done` not seen yet: the next turn's patch still goes out, no notice.
    sessions.prompt(&id, "again", &[]).await.unwrap();
    assert_eq!(
        attention_patch(&mut sub, &id).await,
        json!({"attention": "done"})
    );
    separator(&fx, &sessions, &mut rx).await;

    // Seen: the next turn tells again.
    until_kind(&mut sub, "session.updated").await;
    sessions.mark_seen(&id).await.unwrap();
    sessions.prompt(&id, "third", &[]).await.unwrap();
    assert_eq!(next(&mut rx).await, notice(&id, NoticeKind::Done));
}

#[tokio::test(start_paused = true)]
async fn failed_every_time() {
    let fx = Fixture::new();
    fx.write_script(script(on_prompt(json!([error_end()]))));
    let (sessions, mut rx) = open(&fx);
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    assert_eq!(next(&mut rx).await, notice(&id, NoticeKind::Failed));
    attention_patch(&mut sub, &id).await;
    // Not seen yet: told again.
    sessions.prompt(&id, "again", &[]).await.unwrap();
    assert_eq!(next(&mut rx).await, notice(&id, NoticeKind::Failed));
    assert_eq!(attention_of(&sessions, &id).await, Some(Attention::Failed));
}

#[tokio::test(start_paused = true)]
async fn done_after_failed_is_quiet() {
    let fx = Fixture::new();
    let rules = json!({"prompts": [
        {"match": "fails", "steps": [error_end()]},
        {"steps": [turn_done()]},
    ]});
    fx.write_script(script(rules));
    let (sessions, mut rx) = open(&fx);
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "fails").await;
    assert_eq!(next(&mut rx).await, notice(&id, NoticeKind::Failed));
    attention_patch(&mut sub, &id).await;

    // A turn that ends well keeps the `failed`: the patch goes out, no notice.
    sessions.prompt(&id, "fine", &[]).await.unwrap();
    assert_eq!(
        attention_patch(&mut sub, &id).await,
        json!({"attention": "failed"})
    );
    separator(&fx, &sessions, &mut rx).await;
    assert_eq!(attention_of(&sessions, &id).await, Some(Attention::Failed));
}

#[tokio::test(start_paused = true)]
async fn a_reply_between_turns_tells_done() {
    let fx = Fixture::new();
    let rules = json!({"prompts": [
        {"match": "two", "steps": [
            ev("turn_ended", json!({"reason": "interrupted"})),
            ev("reply_arrived", json!({}))
        ]},
        {"steps": [turn_done()]},
    ]});
    fx.write_script(script(rules));
    let (sessions, mut rx) = open(&fx);
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    assert_eq!(next(&mut rx).await, notice(&id, NoticeKind::Done));
    attention_patch(&mut sub, &id).await;
    sessions.mark_seen(&id).await.unwrap();
    attention_patch(&mut sub, &id).await;

    // The interrupted turn tells nothing; the reply after it, `Done`.
    sessions.prompt(&id, "two", &[]).await.unwrap();
    assert_eq!(next(&mut rx).await, notice(&id, NoticeKind::Done));
    assert_eq!(
        attention_patch(&mut sub, &id).await,
        json!({"attention": "done"})
    );
}

#[tokio::test(start_paused = true)]
async fn interrupt_tells_nothing() {
    let fx = Fixture::new();
    let rules = json!({"prompts": [
        {"match": "long", "steps": [delay(1_000_000)]},
        {"steps": [turn_done()]},
    ]});
    fx.write_script(script(rules));
    let (sessions, mut rx) = open(&fx);
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "long").await;
    until_kind(&mut sub, "session.turn_started").await;
    sessions.interrupt(&id).await.unwrap();
    let ended = until_kind(&mut sub, "session.turn_ended").await;
    assert_eq!(
        ended.last().unwrap()["data"],
        json!({"reason": "interrupted"})
    );
    until(&mut sub, "session.updated", |e| e["session"] == id.as_str()).await;
    separator(&fx, &sessions, &mut rx).await;
    assert_eq!(attention_of(&sessions, &id).await, None);
}

#[tokio::test(start_paused = true)]
async fn an_agent_exit_tells_failed_only_with_a_reason() {
    let fx = Fixture::new();
    let (sessions, mut rx) = open(&fx);
    let mut sub = subscribe(&sessions).await;

    fx.write_script(script(on_prompt(json!([exited(json!(
        "exit code 1: boom"
    ))]))));
    let id = fx.create(&sessions, "go").await;
    assert_eq!(next(&mut rx).await, notice(&id, NoticeKind::Failed));
    until_ended(&mut sub, &id).await;

    // Exited with 0: no reason, no notice.
    fx.write_script(script(on_prompt(json!([exited(Value::Null)]))));
    let quiet = fx.create(&sessions, "go").await;
    until_ended(&mut sub, &quiet).await;
    fx.write_script(script(on_prompt(json!([turn_done()]))));
    separator(&fx, &sessions, &mut rx).await;
}

#[tokio::test(start_paused = true)]
async fn ending_deleting_or_removing_tells_nothing() {
    let fx = Fixture::new();
    let rules = json!({"prompts": [
        {"match": "long", "steps": [delay(1_000_000)]},
        {"steps": [turn_done()]},
    ]});
    fx.write_script(script(rules));
    let other = fx.add_agent(".claude-other", "other", true);
    let (sessions, mut rx) = open(&fx);
    let mut sub = subscribe(&sessions).await;

    // Ended by the user in the middle of a turn.
    let ended = fx.create(&sessions, "long").await;
    until_kind(&mut sub, "session.turn_started").await;
    sessions.end(&ended).await.unwrap();
    until_ended(&mut sub, &ended).await;

    // Deleted while it runs.
    let deleted = fx.create(&sessions, "long").await;
    until_kind(&mut sub, "session.turn_started").await;
    sessions.delete(&deleted).await.unwrap();

    // Its agent removed while it runs.
    let removed = sessions
        .create(&other.id, &fx.work_str(), "long")
        .await
        .unwrap()
        .id;
    until_kind(&mut sub, "session.turn_started").await;
    sessions.remove_agent(&other.id).await.unwrap();

    separator(&fx, &sessions, &mut rx).await;
    assert_eq!(attention_of(&sessions, &ended).await, None);
    let (views, _) = sessions.list().await.unwrap();
    assert!(
        views.iter().all(|v| v.id != deleted && v.id != removed),
        "{views:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn needs_you_on_entering_waiting() {
    let fx = Fixture::new();
    let rules = json!({
        "prompts": [
            {"match": "ask", "steps": [request("q1"), request("q2")]},
            {"steps": [turn_done()]},
        ],
        "answers": [{"match": "deny", "steps": [request("q3")]}, {"steps": []}],
    });
    fx.write_script(script(rules));
    let (sessions, mut rx) = open(&fx);
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "ask").await;

    // The first request: waiting now.
    assert_eq!(next(&mut rx).await, notice(&id, NoticeKind::NeedsYou));
    // The second while the first is open: waiting already.
    until(&mut sub, "session.request", |e| {
        e["data"]["requestId"] == "g1-q2"
    })
    .await;
    separator(&fx, &sessions, &mut rx).await;

    // One of the two answered: still waiting.
    let allow = Answer::Option {
        option_id: "allow".to_string(),
    };
    sessions.answer(&id, "g1-q1", allow).await.unwrap();
    until(&mut sub, "session.request_closed", |e| {
        e["data"]["requestId"] == "g1-q1"
    })
    .await;
    separator(&fx, &sessions, &mut rx).await;

    // Both answered, then another request: waiting again.
    let deny = Answer::Option {
        option_id: "deny".to_string(),
    };
    sessions.answer(&id, "g1-q2", deny).await.unwrap();
    assert_eq!(next(&mut rx).await, notice(&id, NoticeKind::NeedsYou));
    let events = until(&mut sub, "session.request", |e| {
        e["data"]["requestId"] == "g1-q3"
    })
    .await;
    assert!(
        events
            .iter()
            .any(|e| e["type"] == "session.state" && e["data"]["state"] == "running"),
        "{events:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn the_title_and_the_stop_for_the_notifier() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "Fix login bug", START);
    let sessions = fx.open();
    assert_eq!(
        sessions.title_of("01A").await.unwrap().as_deref(),
        Some("Fix login bug")
    );
    assert_eq!(sessions.title_of("nope").await.unwrap(), None);
    let stopping = sessions.stopping();
    assert!(!*stopping.borrow());
    sessions.shutdown().await;
    assert!(*stopping.borrow());
}

async fn ask_a_new_one_to_stop(fx: &Fixture, sessions: &Sessions, text: &str) -> String {
    let mut sub = subscribe(sessions).await;
    let id = fx.create(sessions, text).await;
    until(&mut sub, "session.turn_started", |e| {
        e["session"] == id.as_str()
    })
    .await;
    sessions.ask_to_stop().await;
    assert_eq!(sessions.waiting().borrow().len(), 1);
    id
}

async fn until_none_is_waited_for(sessions: &Sessions) {
    let mut waiting = sessions.waiting();
    let none = waiting.wait_for(Vec::is_empty);
    tokio::time::timeout(WAIT, none).await.unwrap().unwrap();
}

#[tokio::test(start_paused = true)]
async fn stopping_is_no_result() {
    let fx = Fixture::new();
    let rules = json!({"prompts": [
        {"match": "one turn", "steps": [delay(1_000), turn_done()]},
        {"match": "more", "steps": [
            background(json!([bg_item("b0", 1)])),
            delay(1_000),
            turn_done(),
            delay(60_000),
            background(json!([])),
            delay(3_000),
            ev("turn_started", json!({})),
            turn_done(),
            delay(3_000),
            ev("reply_arrived", json!({})),
            delay(3_000),
            ev("turn_started", json!({})),
            turn_done(),
        ]},
        {"steps": [turn_done()]},
    ]});
    fx.write_script(script(rules));
    let (sessions, mut rx) = open(&fx);
    for text in ["one turn", "more"] {
        let id = ask_a_new_one_to_stop(&fx, &sessions, text).await;
        until_none_is_waited_for(&sessions).await;
        assert_eq!(attention_of(&sessions, &id).await, None, "{text}");
        separator(&fx, &sessions, &mut rx).await;
        sessions.end(&id).await.unwrap();
        sessions.go_on().await;
    }
}

#[tokio::test(start_paused = true)]
async fn other_notices_stay() {
    let fx = Fixture::new();
    let rules = json!({
        "prompts": [
            {"match": "fails", "steps": [delay(1_000), error_end()]},
            {"match": "asks", "steps": [delay(1_000), request("q1")]},
            {"match": "long", "steps": [delay(60_000), turn_done()]},
            {"steps": [delay(1_000), turn_done()]},
        ],
        "answers": [{"steps": [turn_done()]}],
    });
    fx.write_script(script(rules));
    let (sessions, mut rx) = open(&fx);

    let fails = ask_a_new_one_to_stop(&fx, &sessions, "fails").await;
    assert_eq!(next(&mut rx).await, notice(&fails, NoticeKind::Failed));
    until_none_is_waited_for(&sessions).await;
    sessions.go_on().await;
    sessions.end(&fails).await.unwrap();

    let asks = ask_a_new_one_to_stop(&fx, &sessions, "asks").await;
    assert_eq!(next(&mut rx).await, notice(&asks, NoticeKind::NeedsYou));
    let allow = Answer::Option {
        option_id: "allow".to_string(),
    };
    sessions.answer(&asks, "g1-q1", allow).await.unwrap();
    until_none_is_waited_for(&sessions).await;
    sessions.prompt(&asks, "again", &[]).await.unwrap();
    assert_eq!(next(&mut rx).await, notice(&asks, NoticeKind::Done));
    sessions.mark_seen(&asks).await.unwrap();
    sessions.go_on().await;
    assert_eq!(next(&mut rx).await, notice(&asks, NoticeKind::Done));
    sessions.end(&asks).await.unwrap();

    let long = ask_a_new_one_to_stop(&fx, &sessions, "long").await;
    sessions.go_on().await;
    assert_eq!(next(&mut rx).await, notice(&long, NoticeKind::Done));
}
