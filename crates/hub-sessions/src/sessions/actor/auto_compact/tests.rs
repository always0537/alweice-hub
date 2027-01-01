use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedReceiver;

use crate::sessions::live::tests::{
    data_of, delay, ev, kinds, live, ready_now, subscribe, sync, turn_done, until, until_kind,
};
use crate::sessions::tests::team::{Rig, nearly_full, new_script, said, turn_failed};
use crate::sessions::{Notice, NoticeKind, Sessions, Subscription, Usage};

fn used(percent: u64) -> Value {
    ev("usage", json!({"used": percent * 10, "size": 1000}))
}

fn compacted() -> Value {
    ev("compact_ended", json!({"ok": true}))
}

fn interrupted() -> Value {
    ev("turn_ended", json!({"reason": "interrupted"}))
}

fn work_of_kind(kind: &str) -> Value {
    let item = json!({"id": "b1", "kind": kind, "description": "x", "startedAt": null});
    ev("background", json!({ "items": [item] }))
}

fn rig_of(rest: Value) -> Rig {
    let rig = Rig::new();
    rig.write_script(new_script(rest));
    rig
}

fn on_go(steps: Value) -> Value {
    json!({"prompts": [{"steps": steps}]})
}

fn compactions(rig: &Rig) -> usize {
    rig.calls_named("command").len()
}

async fn until_settled(rig: &Rig, sub: &mut Subscription, id: &str) -> Vec<Value> {
    let events = until_kind(sub, "session.turn_ended").await;
    sync(&rig.sessions, id).await;
    events
}

async fn compactions_after(rest: Value, text: &str) -> usize {
    let rig = rig_of(rest);
    let mut sub = subscribe(&rig.sessions).await;
    let id = rig.create(text).await;
    until_settled(&rig, &mut sub, &id).await;
    compactions(&rig)
}

fn settled() -> Value {
    ev("settled", json!({}))
}

fn rig_that_settles(prompts: Value) -> (Rig, UnboundedReceiver<Notice>) {
    let (notices, told) = tokio::sync::mpsc::unbounded_channel();
    let rig = Rig::with(|sessions: Sessions| sessions.with_notices(notices));
    let start = json!({"agentSessionId": null, "tellsSettled": true});
    rig.write_script(live(start, json!({ "prompts": prompts })));
    (rig, told)
}

#[tokio::test(start_paused = true)]
async fn an_agent_that_tells_when_it_settled_is_compacted_then() {
    let steps = json!([used(90), turn_done(), delay(1000), settled()]);
    let (rig, _told) = rig_that_settles(json!([{ "steps": steps }]));
    let mut sub = subscribe(&rig.sessions).await;
    let id = rig.create("go").await;
    until_settled(&rig, &mut sub, &id).await;
    assert_eq!(compactions(&rig), 0);
    let events = until_kind(&mut sub, "session.compact_started").await;
    assert!(!kinds(&events).contains(&"session.settled"));
    until_settled(&rig, &mut sub, &id).await;
    assert_eq!(compactions(&rig), 1);
}

#[tokio::test(start_paused = true)]
async fn a_turn_the_agent_goes_on_with_is_told_before_the_compaction() {
    let steps = json!([
        used(90),
        said("Waiting"),
        turn_done(),
        ev("turn_started", json!({})),
        said("Tests passed"),
        turn_done(),
        delay(1000),
        settled(),
    ]);
    let (rig, mut told) = rig_that_settles(json!([{ "steps": steps }]));
    let mut sub = subscribe(&rig.sessions).await;
    let id = rig.create("go").await;
    until_settled(&rig, &mut sub, &id).await;
    let own_turn = until_settled(&rig, &mut sub, &id).await;
    assert_eq!(own_turn.last().unwrap()["data"], json!({"reason": "done"}));
    assert_eq!(
        data_of(&own_turn, "session.text")[0]["delta"],
        "Tests passed"
    );
    assert_eq!(kinds_of(&mut told), [NoticeKind::Done, NoticeKind::Done]);
    assert_eq!(compactions(&rig), 0);
    until_kind(&mut sub, "session.compact_started").await;
    until_settled(&rig, &mut sub, &id).await;
    assert_eq!(compactions(&rig), 1);
}

#[tokio::test(start_paused = true)]
async fn a_message_before_it_settled_puts_the_check_off() {
    let (rig, _told) = rig_that_settles(json!([
        {"match": "go", "steps": [used(90), turn_done()]},
        {"steps": [settled(), delay(1000), turn_done(), delay(1000), settled()]},
    ]));
    let mut sub = subscribe(&rig.sessions).await;
    let id = rig.create("go").await;
    until_settled(&rig, &mut sub, &id).await;
    rig.tell(&id, "more").await;
    until_settled(&rig, &mut sub, &id).await;
    assert_eq!(compactions(&rig), 0);
    until_kind(&mut sub, "session.compact_started").await;
    assert_eq!(compactions(&rig), 1);
}

#[test]
fn a_usage_reaches_a_threshold_at_exactly_that_percent() {
    let usage = |used| Usage { used, size: 1000 };
    assert!(usage(800).reaches(80));
    assert!(usage(1100).reaches(80));
    assert!(!usage(799).reaches(80));
    assert!(!usage(1000).reaches(0));
}

#[tokio::test(start_paused = true)]
async fn a_full_conversation_is_compacted_when_its_turn_is_done() {
    for (steps, expected) in [
        (json!([used(80), turn_done()]), 1),
        (json!([used(79), turn_done()]), 0),
        (json!([turn_done()]), 0),
    ] {
        let times = compactions_after(on_go(steps.clone()), "go").await;
        assert_eq!(times, expected, "{steps}");
    }
}

#[tokio::test(start_paused = true)]
async fn the_threshold_of_the_conversation_goes_before_the_default() {
    let rig = rig_of(on_go(json!([used(50), turn_done()])));
    let mut sub = subscribe(&rig.sessions).await;
    let (own, follows) = (rig.quiet().await, rig.quiet().await);
    for (default, of_own, expected) in [
        (80, Some(40), [1, 0]),
        (30, Some(0), [0, 1]),
        (60, None, [0, 0]),
        (50, None, [1, 1]),
    ] {
        let sessions = &rig.sessions;
        sessions.set_auto_compact_default(default).await.unwrap();
        sessions.set_auto_compact(&own, of_own).await.unwrap();
        for (id, expected) in [(&own, expected[0]), (&follows, expected[1])] {
            let before = compactions(&rig);
            rig.tell(id, "go").await;
            until_settled(&rig, &mut sub, id).await;
            assert_eq!(compactions(&rig) - before, expected, "{default} {of_own:?}");
            if expected == 1 {
                until_settled(&rig, &mut sub, id).await;
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn the_end_of_a_compaction_starts_no_other() {
    let rig = rig_of(json!({
        "prompts": [{"steps": [used(90), turn_done()]}],
        "commands": [{"steps": [compacted(), turn_done(), used(95)]}],
    }));
    let mut sub = subscribe(&rig.sessions).await;
    let id = rig.create("go").await;
    until_settled(&rig, &mut sub, &id).await;
    until_kind(&mut sub, "session.usage").await;
    sync(&rig.sessions, &id).await;
    assert_eq!(compactions(&rig), 1);

    let by_user = super::COMPACT;
    rig.sessions.command(&id, by_user).await.unwrap();
    until_kind(&mut sub, "session.usage").await;
    sync(&rig.sessions, &id).await;
    assert_eq!(compactions(&rig), 2);

    rig.tell(&id, "go").await;
    until_settled(&rig, &mut sub, &id).await;
    assert_eq!(compactions(&rig), 3);
}

#[tokio::test(start_paused = true)]
async fn only_a_conversation_at_rest_is_compacted() {
    for (steps, expected) in [
        (json!([used(90), turn_failed("no network")]), 0),
        (json!([used(90), interrupted()]), 0),
        (json!([used(90), work_of_kind("shell"), turn_done()]), 0),
        (json!([used(90), work_of_kind("scheduled"), turn_done()]), 1),
    ] {
        let times = compactions_after(on_go(steps.clone()), "go").await;
        assert_eq!(times, expected, "{steps}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_question_to_the_user_holds_the_compaction_back() {
    let rig = rig_of(on_go(json!([used(90), delay(1000), turn_done()])));
    let mut sub = subscribe(&rig.sessions).await;
    let id = rig.create("go").await;
    rig.asked_by_the_hub(&id).await;
    until_settled(&rig, &mut sub, &id).await;
    assert_eq!(rig.requests(&id).await.len(), 1);
    assert_eq!(compactions(&rig), 0);
}

#[tokio::test(start_paused = true)]
async fn a_used_up_quota_holds_the_compaction_back() {
    let steps = json!([used(90), nearly_full(), turn_done()]);
    let rig = rig_of(on_go(steps));
    let id = rig.create("go").await;
    rig.wait_ended(&id).await;
    assert_eq!(compactions(&rig), 0);
}

#[tokio::test(start_paused = true)]
async fn a_hub_about_to_stop_compacts_nothing() {
    let rig = rig_of(on_go(json!([used(90), turn_done()])));
    let mut sub = subscribe(&rig.sessions).await;
    let id = rig.quiet().await;
    rig.sessions.ask_to_stop().await;
    rig.tell(&id, "go").await;
    until_settled(&rig, &mut sub, &id).await;
    assert_eq!(compactions(&rig), 0);
}

#[tokio::test(start_paused = true)]
async fn a_stop_that_comes_too_late_holds_the_compaction_back() {
    let rig = rig_of(json!({
        "prompts": [{"steps": [used(90)]}],
        "interrupt": {"endTurn": false, "steps": [turn_done()]},
    }));
    let mut sub = subscribe(&rig.sessions).await;
    let id = rig.create("go").await;
    until_kind(&mut sub, "session.usage").await;
    rig.stop(&id).await;
    let events = until_settled(&rig, &mut sub, &id).await;
    assert_eq!(events.last().unwrap()["data"], json!({"reason": "done"}));
    assert_eq!(compactions(&rig), 0);
}

#[tokio::test(start_paused = true)]
async fn a_queued_compaction_of_the_user_is_the_one_that_runs() {
    let rig = rig_of(on_go(json!([used(90), delay(1000), turn_done()])));
    let mut sub = subscribe(&rig.sessions).await;
    let id = rig.create("go").await;
    let by_user = super::COMPACT;
    rig.sessions.command(&id, by_user).await.unwrap();
    let events = until_kind(&mut sub, "session.compact_started").await;
    assert_eq!(events.last().unwrap()["data"], json!({"trigger": "manual"}));
    until_settled(&rig, &mut sub, &id).await;
    assert_eq!(compactions(&rig), 1);
}

#[tokio::test(start_paused = true)]
async fn an_unread_message_holds_the_compaction_back() {
    let rig = rig_of(json!({
        "prompts": [{"steps": [used(90), delay(1000), turn_done()]}],
        "addPrompts": [{"read": "never"}],
    }));
    let mut sub = subscribe(&rig.sessions).await;
    let id = rig.create("go").await;
    rig.tell(&id, "more").await;
    until_settled(&rig, &mut sub, &id).await;
    assert_eq!(compactions(&rig), 0);
}

fn rig_that_compacts(steps: Value, add_prompts: Value) -> (Rig, UnboundedReceiver<Notice>) {
    let (notices, told) = tokio::sync::mpsc::unbounded_channel();
    let rig = Rig::with(|sessions: Sessions| sessions.with_notices(notices));
    rig.write_script(new_script(json!({
        "prompts": [{"steps": [used(90), said("Built"), turn_done()]}],
        "commands": [{"steps": steps}],
        "addPrompts": add_prompts,
    })));
    (rig, told)
}

fn kinds_of(told: &mut UnboundedReceiver<Notice>) -> Vec<NoticeKind> {
    std::iter::from_fn(|| told.try_recv().ok())
        .map(|notice| notice.kind)
        .collect()
}

async fn worker_in_a_compaction(rig: &Rig, sub: &mut Subscription) -> String {
    let id = rig.worker().await;
    rig.tell(&id, "go").await;
    until_settled(rig, sub, &id).await;
    id
}

#[tokio::test(start_paused = true)]
async fn a_compaction_of_the_hub_leaves_only_its_line() {
    let steps = json!([said("Summarized"), used(10), compacted(), turn_done()]);
    let (rig, _told) = rig_that_compacts(steps, json!([]));
    let mut sub = subscribe(&rig.sessions).await;
    let id = worker_in_a_compaction(&rig, &mut sub).await;
    let events = until_settled(&rig, &mut sub, &id).await;
    let of_the_talk = |kind: &&str| {
        ![
            "session.state",
            "session.updated",
            "session.patch",
            "session.usage",
        ]
        .contains(kind)
    };
    let shown: Vec<&str> = kinds(&events).into_iter().filter(of_the_talk).collect();
    assert_eq!(
        shown,
        [
            "session.turn_started",
            "session.compact_started",
            "session.compact_ended",
            "session.turn_ended",
        ]
    );
    let started = data_of(&events, "session.compact_started");
    assert_eq!(started, [&json!({"trigger": "hub"})]);
    let patches = data_of(&events, "session.patch");
    assert!(patches.iter().all(|p| p.get("lastSentAt").is_none()));
    let items = rig.items(&id).await["items"].take();
    assert_eq!(
        items,
        json!([
            {"type": "user", "text": "go"},
            {"type": "assistant", "text": "Built", "messageId": "Built"},
            {"type": "compaction", "trigger": "hub"},
        ])
    );
}

#[tokio::test(start_paused = true)]
async fn the_end_of_a_compaction_of_the_hub_is_told_to_nobody() {
    for end in [turn_done(), turn_failed("Too long")] {
        let (rig, mut told) = rig_that_compacts(json!([end]), json!([]));
        let mut sub = subscribe(&rig.sessions).await;
        let id = worker_in_a_compaction(&rig, &mut sub).await;
        assert_eq!(kinds_of(&mut told), [NoticeKind::Done]);
        let events = until_settled(&rig, &mut sub, &id).await;
        let mut expected = end["data"].clone();
        expected["byHub"] = json!(true);
        assert_eq!(events.last().unwrap()["data"], expected);
        assert_eq!(kinds_of(&mut told), []);
        let session = rig.listed(&id).await;
        assert_eq!(session["attention"], "done", "{end}");
        assert_eq!(session["report"]["no"], 1, "{end}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_stop_during_a_compaction_of_the_hub_is_told_as_ever() {
    let (rig, _told) = rig_that_compacts(json!([]), json!([]));
    let mut sub = subscribe(&rig.sessions).await;
    let id = worker_in_a_compaction(&rig, &mut sub).await;
    until_kind(&mut sub, "session.compact_started").await;
    rig.stop(&id).await;
    let events = until_settled(&rig, &mut sub, &id).await;
    let ended = json!({"reason": "interrupted"});
    assert_eq!(events.last().unwrap()["data"], ended);
    assert_eq!(rig.report(&id).await["state"], "stopped");
}

#[tokio::test(start_paused = true)]
async fn an_answer_to_a_message_sent_during_the_compaction_is_told() {
    let steps = json!([delay(1000), used(10), compacted(), turn_done()]);
    for (read, own_turn) in [("step", false), ("turn", true)] {
        let mut answer = vec![said("Yes")];
        if own_turn {
            answer.push(turn_done());
        }
        let add_prompts = json!([{"read": read, "steps": answer}]);
        let (rig, mut told) = rig_that_compacts(steps.clone(), add_prompts);
        let mut sub = subscribe(&rig.sessions).await;
        let id = worker_in_a_compaction(&rig, &mut sub).await;
        assert_eq!(kinds_of(&mut told), [NoticeKind::Done]);
        until_kind(&mut sub, "session.compact_started").await;
        rig.tell(&id, "Is it done?").await;
        until(&mut sub, "session.text", |e| e["data"]["delta"] == "Yes").await;
        let events = until_settled(&rig, &mut sub, &id).await;
        assert_eq!(events.last().unwrap()["data"], json!({"reason": "done"}));
        assert_eq!(kinds_of(&mut told), [NoticeKind::Done], "{read}");
        let report = rig.report(&id).await;
        assert_eq!(report["no"], 2, "{read}: {report}");
        assert!(
            report["reply"].as_str().unwrap().contains("Yes"),
            "{report}"
        );
        assert_eq!(compactions(&rig), 1, "{read}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_compaction_the_agent_refuses_is_only_logged() {
    let rig = rig_of(json!({
        "prompts": [{"steps": [used(90), turn_done()]}],
        "commands": [{"error": {"kind": "rejected", "message": "not now"}}],
    }));
    let mut sub = subscribe(&rig.sessions).await;
    let id = rig.create("go").await;
    until_settled(&rig, &mut sub, &id).await;
    let after = ready_now(&mut sub).await;
    assert!(data_of(&after, "session.turn_started").is_empty());
    assert_eq!(rig.listed(&id).await["turnRunning"], false);
    assert!(rig.fx.log_text().contains("Couldn't compact session"));
}
