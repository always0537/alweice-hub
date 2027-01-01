use std::time::Duration;

use hub_agent_base::session::{Answer, Mail, MailFrom};
use serde_json::{Value, json};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use ulid::Ulid;

use crate::sessions::live::tests::{
    background, bg_item, delay, ev, exited, live, on_prompt, request, subscribe, turn_done, until,
    until_ended, until_kind,
};
use crate::sessions::tests::{Fixture, S1, START};
use crate::sessions::{
    Attention, Caller, NewWorker, Notice, NoticeKind, Sessions, Subscription, TeamMember,
};

const WAIT: Duration = Duration::from_secs(600);

fn script(rules: Value) -> Value {
    live(json!({"agentSessionId": null}), rules)
}

fn error_end() -> Value {
    ev("turn_ended", json!({"reason": "error", "message": "boom"}))
}

fn open(fx: &Fixture) -> (Sessions, UnboundedReceiver<Notice>) {
    let (tx, rx) = unbounded_channel();
    (fx.open().with_notices(tx), rx)
}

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
        by_user: true,
        again: false,
        quota_until: None,
    }
}

fn by_the_agent(id: &str, kind: NoticeKind) -> Notice {
    Notice {
        by_user: false,
        ..notice(id, kind)
    }
}

fn done_again(id: &str) -> Notice {
    Notice {
        again: true,
        ..notice(id, NoticeKind::Done)
    }
}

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
async fn done_again_unseen_says_again() {
    let fx = Fixture::new();
    fx.write_script(script(on_prompt(json!([turn_done()]))));
    let (sessions, mut rx) = open(&fx);
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    assert_eq!(next(&mut rx).await, notice(&id, NoticeKind::Done));
    attention_patch(&mut sub, &id).await;

    sessions.prompt(&id, "again", &[]).await.unwrap();
    assert_eq!(
        attention_patch(&mut sub, &id).await,
        json!({"attention": "done"})
    );
    assert_eq!(next(&mut rx).await, done_again(&id));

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
    sessions.prompt(&id, "again", &[]).await.unwrap();
    assert_eq!(next(&mut rx).await, notice(&id, NoticeKind::Failed));
    assert_eq!(attention_of(&sessions, &id).await, Some(Attention::Failed));
}

#[tokio::test(start_paused = true)]
async fn done_after_failed_says_again() {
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

    sessions.prompt(&id, "fine", &[]).await.unwrap();
    assert_eq!(
        attention_patch(&mut sub, &id).await,
        json!({"attention": "failed"})
    );
    assert_eq!(next(&mut rx).await, done_again(&id));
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

    sessions.prompt(&id, "two", &[]).await.unwrap();
    assert_eq!(next(&mut rx).await, by_the_agent(&id, NoticeKind::Done));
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

    let ended = fx.create(&sessions, "long").await;
    until_kind(&mut sub, "session.turn_started").await;
    sessions.end(&ended).await.unwrap();
    until_ended(&mut sub, &ended).await;

    let deleted = fx.create(&sessions, "long").await;
    until_kind(&mut sub, "session.turn_started").await;
    sessions.delete(&deleted).await.unwrap();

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

    assert_eq!(next(&mut rx).await, notice(&id, NoticeKind::NeedsYou));
    until(&mut sub, "session.request", |e| {
        e["data"]["requestId"] == "g1-q2"
    })
    .await;
    separator(&fx, &sessions, &mut rx).await;

    let allow = Answer::Option {
        option_id: "allow".to_string(),
    };
    sessions.answer(&id, "g1-q1", allow).await.unwrap();
    until(&mut sub, "session.request_closed", |e| {
        e["data"]["requestId"] == "g1-q1"
    })
    .await;
    separator(&fx, &sessions, &mut rx).await;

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
    sessions.shutdown(None).await;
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
    assert_eq!(next(&mut rx).await, by_the_agent(&asks, NoticeKind::Done));
    sessions.end(&asks).await.unwrap();

    let long = ask_a_new_one_to_stop(&fx, &sessions, "long").await;
    sessions.go_on().await;
    assert_eq!(next(&mut rx).await, notice(&long, NoticeKind::Done));
}

fn mail(text: &str) -> Mail {
    let from = MailFrom {
        session: "01LEAD".to_string(),
        title: "Ship v1".to_string(),
        agent: "Boss".to_string(),
        machine: "OFFICE-PC".to_string(),
    };
    Mail::new(from, text.to_string())
}

fn a_worker(fx: &Fixture) -> NewWorker {
    NewWorker {
        agent_id: fx.ok.id.clone(),
        cwd: fx.work_str(),
        lead: TeamMember {
            session: "01LEAD".to_string(),
            hub: "01HUB".to_string(),
            title: "Ship v1".to_string(),
            machine: "OFFICE-PC".to_string(),
        },
        lead_agent: "Boss".to_string(),
        opened_by: mail("").from,
        task: "the task".to_string(),
        title: None,
        model: None,
    }
}

async fn done_by_user(rx: &mut UnboundedReceiver<Notice>) -> bool {
    let notice = next(rx).await;
    assert_eq!(notice.kind, NoticeKind::Done);
    notice.by_user
}

#[tokio::test(start_paused = true)]
async fn a_turn_with_the_users_words_says_so() {
    let fx = Fixture::new();
    let rules = json!({
        "prompts": [
            {"match": "open letter", "steps": []},
            {"match": "letter", "steps": [turn_done()]},
            {"steps": [turn_done(), delay(1_000), ev("turn_started", json!({})), turn_done()]},
        ],
        "addPrompts": [{"steps": [turn_done()]}],
    });
    fx.write_script(script(rules));
    let (sessions, mut rx) = open(&fx);

    let id = fx.create(&sessions, "the first").await;
    assert!(done_by_user(&mut rx).await);
    assert!(!done_by_user(&mut rx).await, "the agent went on by itself");

    sessions.prompt(&id, "a message", &[]).await.unwrap();
    assert!(done_by_user(&mut rx).await);
    assert!(!done_by_user(&mut rx).await);

    sessions.prompt_mail(&id, mail("letter")).await.unwrap();
    assert!(!done_by_user(&mut rx).await);
    let open_letter = mail("open letter");
    sessions.prompt_mail(&id, open_letter).await.unwrap();
    sessions.prompt(&id, "meanwhile", &[]).await.unwrap();
    assert!(done_by_user(&mut rx).await);

    let caller = Caller::Here;
    let worker = sessions.start_worker(Ulid::new(), a_worker(&fx), caller);
    worker.await.unwrap();
    assert!(!done_by_user(&mut rx).await);
}

#[tokio::test(start_paused = true)]
async fn words_read_in_the_next_turn_are_of_that_turn() {
    let fx = Fixture::new();
    let mut rules = on_prompt(json!([delay(100), turn_done()]));
    rules["addPrompts"] = json!([{"read": "turn", "turnDelayMs": 1000}]);
    fx.write_script(script(rules));
    let (sessions, mut rx) = open(&fx);
    let id = fx.create(&sessions, "").await;
    sessions.prompt_mail(&id, mail("a letter")).await.unwrap();
    sessions.prompt(&id, "later", &[]).await.unwrap();
    assert!(!done_by_user(&mut rx).await);
    assert!(done_by_user(&mut rx).await);
}

#[tokio::test(start_paused = true)]
async fn a_reply_from_the_card_is_the_users_words_and_an_answer_is_not() {
    let fx = Fixture::new();
    let rules = json!({
        "prompts": [{"steps": [request("q1")]}],
        "answers": [{"steps": [turn_done()]}],
        "addPrompts": [{"steps": [turn_done()]}],
    });
    fx.write_script(script(rules));
    let (sessions, mut rx) = open(&fx);
    let id = fx.create(&sessions, "").await;
    let asks = by_the_agent(&id, NoticeKind::NeedsYou);
    let allow = Answer::Option {
        option_id: "allow".to_string(),
    };

    sessions.prompt_mail(&id, mail("a letter")).await.unwrap();
    assert_eq!(next(&mut rx).await, asks);
    sessions.answer(&id, "g1-q1", allow).await.unwrap();
    assert!(!done_by_user(&mut rx).await);

    sessions.prompt_mail(&id, mail("a letter")).await.unwrap();
    assert_eq!(next(&mut rx).await, asks);
    sessions.reply(&id, "g1-q1", "Not that one").await.unwrap();
    assert!(done_by_user(&mut rx).await);
}

#[tokio::test(start_paused = true)]
async fn a_notice_says_whose_the_session_was_then() {
    let fx = Fixture::new();
    fx.write_script(script(on_prompt(json!([error_end()]))));
    let (sessions, mut rx) = open(&fx);
    let id = fx.create(&sessions, "go").await;
    let own = next(&mut rx).await;
    assert_eq!(own, notice(&id, NoticeKind::Failed));
    assert!(own.is_own());

    let another_hub = Caller::Elsewhere {
        launch: None,
        tools: None,
    };
    let (_, launch) = sessions.take_over(&id, another_hub).await.unwrap();
    let taken = launch.unwrap().label();
    sessions.prompt(&id, "again", &[]).await.unwrap();
    let theirs = next(&mut rx).await;
    let expected = Notice {
        owner: Some(taken),
        ..notice(&id, NoticeKind::Failed)
    };
    assert_eq!(theirs, expected);
    assert!(!theirs.is_own());
}
