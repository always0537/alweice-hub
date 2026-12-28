use std::path::Path;
use std::sync::Arc;

use hub_agent_base::session::{
    AgentCtx, Answer, DriverError, ExistingSession, LiveSession, Reply, SessionDriver,
    SessionEvent, StartSpec, Transcript,
};
use serde_json::{Value, json};

use crate::sessions::live::tests::{
    delay, ev, exited, live, on_prompt, ready_now, request, subscribe, turn_done, until,
    until_ended, until_kind,
};
use crate::sessions::tests::{Fixture, S1, S2, START};
use crate::sessions::{Attention, SessionError, Sessions, Subscription};

/// A script whose sessions each get a new agent id, with these prompt rules.
fn script(rules: Value) -> Value {
    live(json!({"agentSessionId": null}), rules)
}

fn error_end() -> Value {
    ev("turn_ended", json!({"reason": "error", "message": "boom"}))
}

/// The three marks of a session as the database holds them, keyed as the API shows them.
fn stored(fx: &Fixture, id: &str) -> Value {
    fx.conn()
        .query_row(
            "SELECT attention, pinned_at, last_sent_at FROM sessions WHERE id = ?1",
            [id],
            |r| {
                Ok(json!({
                    "attention": r.get::<_, Option<String>>(0)?,
                    "pinnedAt": r.get::<_, Option<i64>>(1)?,
                    "lastSentAt": r.get::<_, Option<i64>>(2)?,
                }))
            },
        )
        .unwrap()
}

/// A `session.patch` carries one key, with the value the database holds now (V10).
fn check_patch(fx: &Fixture, event: &Value) {
    assert_eq!(event["type"], "session.patch", "{event}");
    let data = event["data"].as_object().unwrap();
    assert_eq!(data.len(), 1, "{event}");
    let now = stored(fx, event["session"].as_str().unwrap());
    for (key, value) in data {
        assert_eq!(&now[key], value, "{event}");
    }
}

/// The next `session.patch` that carries `key`, checked against the database.
async fn patch_of(fx: &Fixture, sub: &mut Subscription, key: &str) -> Value {
    let events = until(sub, "session.patch", |e| e["data"].get(key).is_some()).await;
    let patch = events.last().unwrap().clone();
    check_patch(fx, &patch);
    patch
}

/// The `session.patch` messages among `events` that carry `key`.
fn patches<'a>(events: &'a [Value], key: &str) -> Vec<&'a Value> {
    events
        .iter()
        .filter(|e| e["type"] == "session.patch" && e["data"].get(key).is_some())
        .collect()
}

async fn attention_of(sessions: &Sessions, id: &str) -> Option<Attention> {
    let (views, _) = sessions.list().await.unwrap();
    views.into_iter().find(|v| v.id == id).unwrap().attention
}

#[tokio::test(start_paused = true)]
async fn views_carry_the_marks() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "marked", START - 10);
    fx.conn()
        .execute(
            "UPDATE sessions SET attention = 'failed', pinned_at = ?1, last_sent_at = ?2
             WHERE id = '01A'",
            [START - 5, START - 3],
        )
        .unwrap();
    fx.write_script(script(on_prompt(json!([turn_done()]))));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;

    let (views, _) = sessions.list().await.unwrap();
    assert_eq!(views[0].attention, Some(Attention::Failed));
    assert_eq!(views[0].pinned_at, Some(START - 5));
    assert_eq!(views[0].last_sent_at, Some(START - 3));
    let json = serde_json::to_value(&views[0]).unwrap();
    assert_eq!(json["attention"], "failed");
    assert_eq!(json["pinnedAt"], START - 5);
    assert_eq!(json["lastSentAt"], START - 3);
    let opened = sessions.items("01A").await.unwrap();
    assert_eq!(opened.session, views[0]);

    // A new session: the three keys, null.
    let id = fx.create(&sessions, "go").await;
    let added = until_kind(&mut sub, "session.added").await;
    let data = &added.last().unwrap()["data"];
    for key in ["attention", "pinnedAt", "lastSentAt"] {
        assert_eq!(data.get(key), Some(&Value::Null), "{key}: {data}");
    }
    // `session.updated` carries what the database holds.
    let ended = until(&mut sub, "session.updated", |e| e["session"] == id.as_str()).await;
    let data = &ended.last().unwrap()["data"];
    assert_eq!(data["attention"], "done");
    assert_eq!(data["pinnedAt"], Value::Null);
    assert_eq!(data["lastSentAt"], START);
    let opened = sessions.items(&id).await.unwrap();
    let json = serde_json::to_value(&opened.session).unwrap();
    assert_eq!(json["attention"], "done");
    assert_eq!(json["lastSentAt"], START);
}

#[tokio::test(start_paused = true)]
async fn turn_done_sets_done() {
    let fx = Fixture::new();
    fx.write_script(script(on_prompt(json!([turn_done()]))));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    let before = until_kind(&mut sub, "session.turn_ended").await;
    assert!(patches(&before, "attention").is_empty(), "{before:?}");
    let patch = patch_of(&fx, &mut sub, "attention").await;
    assert_eq!(patch["session"], id.as_str());
    assert_eq!(patch["data"], json!({"attention": "done"}));
    assert_eq!(attention_of(&sessions, &id).await, Some(Attention::Done));
}

#[tokio::test(start_paused = true)]
async fn turn_error_sets_failed_and_done_keeps_it() {
    let fx = Fixture::new();
    let rules = json!({"prompts": [
        {"match": "fine", "steps": [turn_done()]},
        {"steps": [error_end()]},
    ]});
    fx.write_script(script(rules));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    let patch = patch_of(&fx, &mut sub, "attention").await;
    assert_eq!(patch["data"], json!({"attention": "failed"}));
    assert_eq!(attention_of(&sessions, &id).await, Some(Attention::Failed));

    // A turn that ends well does not replace it; the patch still goes out.
    sessions.prompt(&id, "fine", &[]).await.unwrap();
    let patch = patch_of(&fx, &mut sub, "attention").await;
    assert_eq!(patch["data"], json!({"attention": "failed"}));
    assert_eq!(attention_of(&sessions, &id).await, Some(Attention::Failed));
}

#[tokio::test(start_paused = true)]
async fn interrupt_leaves_no_attention() {
    let fx = Fixture::new();
    fx.write_script(script(on_prompt(json!([delay(1_000_000)]))));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    let mut events = until_kind(&mut sub, "session.turn_started").await;
    assert_eq!(sessions.interrupt(&id).await, Ok(()));
    events.extend(until_kind(&mut sub, "session.turn_ended").await);
    assert_eq!(
        events.last().unwrap()["data"],
        json!({"reason": "interrupted"})
    );
    events.extend(until_kind(&mut sub, "session.updated").await);
    events.extend(ready_now(&mut sub).await);
    assert!(patches(&events, "attention").is_empty(), "{events:?}");
    assert_eq!(attention_of(&sessions, &id).await, None);
    assert_eq!(stored(&fx, &id)["attention"], Value::Null);
}

#[tokio::test(start_paused = true)]
async fn agent_exit_sets_failed_only_with_a_reason() {
    let fx = Fixture::new();
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;

    for reason in ["exit code 1: boom", "terminated"] {
        fx.write_script(script(on_prompt(json!([exited(json!(reason))]))));
        let id = fx.create(&sessions, "go").await;
        let events = until_ended(&mut sub, &id).await;
        let found = patches(&events, "attention");
        assert_eq!(found.len(), 1, "{reason}: {events:?}");
        assert_eq!(found[0]["data"], json!({"attention": "failed"}));
        check_patch(&fx, found[0]);
        assert_eq!(
            events.last().unwrap()["data"]["attention"],
            "failed",
            "{reason}"
        );
        assert_eq!(attention_of(&sessions, &id).await, Some(Attention::Failed));
    }

    // Exited with 0: no reason, nothing to see.
    fx.write_script(script(on_prompt(json!([exited(Value::Null)]))));
    let id = fx.create(&sessions, "go").await;
    let mut events = until_ended(&mut sub, &id).await;
    events.extend(ready_now(&mut sub).await);
    assert!(patches(&events, "attention").is_empty(), "{events:?}");
    assert_eq!(attention_of(&sessions, &id).await, None);

    // Ended by the user, even when the CLI has to be killed (`terminated`): nothing either.
    let mut rules = on_prompt(json!([delay(1_000_000)]));
    rules["close"] = json!({"exit": false});
    fx.write_script(script(rules));
    let id = fx.create(&sessions, "go").await;
    until_kind(&mut sub, "session.turn_started").await;
    sessions.end(&id).await.unwrap();
    let mut events = until_ended(&mut sub, &id).await;
    events.extend(ready_now(&mut sub).await);
    assert!(patches(&events, "attention").is_empty(), "{events:?}");
    assert_eq!(attention_of(&sessions, &id).await, None);
}

#[tokio::test(start_paused = true)]
async fn resume_failure_leaves_no_attention() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "ended", START);
    fx.write_script(live(
        json!({"error": {"kind": "spawn", "message": "nope"}}),
        json!({}),
    ));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let err = sessions.resume("01A", None).await.unwrap_err();
    assert!(matches!(err, SessionError::AgentStartFailed(_)), "{err:?}");
    let events = ready_now(&mut sub).await;
    assert!(
        events.iter().all(|e| e["type"] != "session.patch"),
        "{events:?}"
    );
    assert_eq!(attention_of(&sessions, "01A").await, None);
}

/// A live session whose CLI ends with a reason before it is ready.
struct ExitsFirst {
    events: Vec<SessionEvent>,
}

#[async_trait::async_trait]
impl LiveSession for ExitsFirst {
    fn agent_session_id(&self) -> &str {
        S1
    }

    async fn next_event(&mut self) -> Option<SessionEvent> {
        self.events.pop()
    }

    async fn prompt(
        &mut self,
        _prompt: &hub_agent_base::session::Prompt,
    ) -> Result<(), DriverError> {
        Err(DriverError::Exited)
    }

    async fn interrupt(&mut self) -> Result<Reply, DriverError> {
        Err(DriverError::Exited)
    }

    async fn answer(&mut self, _request_id: &str, _answer: Answer) -> Result<(), DriverError> {
        Err(DriverError::Exited)
    }

    async fn set_model(&mut self, _model: &str) -> Result<Reply, DriverError> {
        Err(DriverError::Exited)
    }

    async fn set_mode(&mut self, _mode: &str) -> Result<Reply, DriverError> {
        Err(DriverError::Exited)
    }

    async fn close(&mut self) {}

    fn kill(&mut self) {}
}

/// Reads through the script driver; starts [`ExitsFirst`].
struct ExitsFirstDriver {
    inner: Arc<dyn SessionDriver>,
}

#[async_trait::async_trait]
impl SessionDriver for ExitsFirstDriver {
    async fn history(
        &self,
        ctx: AgentCtx<'_>,
        agent_session_id: &str,
        cwd: &Path,
    ) -> Result<Transcript, DriverError> {
        self.inner.history(ctx, agent_session_id, cwd).await
    }

    async fn list_existing(
        &self,
        ctx: AgentCtx<'_>,
        cwd: &Path,
    ) -> Result<Vec<ExistingSession>, DriverError> {
        self.inner.list_existing(ctx, cwd).await
    }

    async fn start(
        &self,
        _ctx: AgentCtx<'_>,
        _spec: StartSpec,
    ) -> Result<Box<dyn LiveSession>, DriverError> {
        Ok(Box::new(ExitsFirst {
            events: vec![SessionEvent::Exited {
                reason: Some("exit code 1: boom".to_string()),
            }],
        }))
    }
}

#[tokio::test(start_paused = true)]
async fn exit_before_ready_leaves_attention() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "none", START);
    fx.add_row("01B", &fx.ok, S2, "done", START);
    fx.conn()
        .execute(
            "UPDATE sessions SET attention = 'done' WHERE id = '01B'",
            [],
        )
        .unwrap();
    let driver = Arc::new(ExitsFirstDriver {
        inner: fx.driver.clone(),
    });
    let sessions = fx.open_with(Some(fx.env()), driver);
    let mut sub = subscribe(&sessions).await;
    for (id, before) in [("01A", None), ("01B", Some(Attention::Done))] {
        sessions.resume(id, None).await.unwrap();
        let mut events = until_ended(&mut sub, id).await;
        assert_eq!(
            events.last().unwrap()["data"]["exitReason"],
            "exit code 1: boom"
        );
        events.extend(ready_now(&mut sub).await);
        assert!(patches(&events, "attention").is_empty(), "{events:?}");
        assert_eq!(attention_of(&sessions, id).await, before, "{id}");
    }
}

#[tokio::test(start_paused = true)]
async fn agent_status_alone_is_not_failed() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.off, S1, "off", START);
    let rules = json!({
        "prompts": [{"steps": [request("q1")]}],
        "answers": [{"steps": [error_end()]}],
    });
    fx.write_script(script(rules));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    // An agent that is not signed in is no failure.
    assert_eq!(attention_of(&sessions, "01A").await, None);

    let id = fx.create(&sessions, "go").await;
    until_kind(&mut sub, "session.request").await;
    std::fs::remove_file(fx.home.join(".claude").join(".credentials.json")).unwrap();
    let answer = Answer::Option {
        option_id: "allow".to_string(),
    };
    sessions.answer(&id, "g1-q1", answer).await.unwrap();
    let patch = patch_of(&fx, &mut sub, "attention").await;
    assert_eq!(patch["data"], json!({"attention": "failed"}));
    let (views, _) = sessions.list().await.unwrap();
    let view = views.iter().find(|v| v.id == id).unwrap();
    assert_ne!(view.agent_status, hub_agent_base::Status::Ok);
    assert_eq!(view.attention, Some(Attention::Failed));
}

#[tokio::test(start_paused = true)]
async fn last_sent_only_when_the_agent_got_it() {
    let fx = Fixture::new();
    let rules = json!({
        "prompts": [{"match": "long", "steps": [request("q1")]}, {"steps": [turn_done()]}],
        "answers": [{"steps": [turn_done()]}],
    });
    fx.write_script(script(rules.clone()));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;

    // The first message of a new session is sent from the Hub.
    let id = fx.create(&sessions, "first").await;
    let patch = patch_of(&fx, &mut sub, "lastSentAt").await;
    assert_eq!(patch["session"], id.as_str());
    assert_eq!(patch["data"], json!({"lastSentAt": START}));
    until_kind(&mut sub, "session.turn_ended").await;
    until_kind(&mut sub, "session.updated").await;

    // Started without one: nothing was sent.
    let blank = fx.create(&sessions, "").await;
    let _ = sessions.items(&blank).await.unwrap();
    let events = ready_now(&mut sub).await;
    assert!(patches(&events, "lastSentAt").is_empty(), "{events:?}");
    assert_eq!(stored(&fx, &blank)["lastSentAt"], Value::Null);

    // A prompt sent at once.
    fx.clock.advance(5);
    sessions.prompt(&id, "more", &[]).await.unwrap();
    let patch = patch_of(&fx, &mut sub, "lastSentAt").await;
    assert_eq!(patch["data"], json!({"lastSentAt": START + 5}));
    until_kind(&mut sub, "session.turn_ended").await;
    until_kind(&mut sub, "session.updated").await;

    // Sending does not change the time of the session.
    fx.clock.advance(5);
    sessions.prompt(&id, "long", &[]).await.unwrap();
    let events = until_kind(&mut sub, "session.request").await;
    assert_eq!(patches(&events, "lastSentAt").len(), 1, "{events:?}");
    assert!(
        events.iter().all(|e| e["type"] != "session.updated"),
        "{events:?}"
    );
    assert_eq!(stored(&fx, &id)["lastSentAt"], START + 10);
    let (views, _) = sessions.list().await.unwrap();
    let view = views.iter().find(|v| v.id == id).unwrap();
    assert_eq!(view.updated_at, START + 5);
    assert_eq!(view.last_sent_at, Some(START + 10));

    // Given to the agent while it works: not read yet.
    fx.clock.advance(5);
    sessions.prompt(&id, "queued", &[]).await.unwrap();
    let _ = sessions.items(&id).await.unwrap();
    let events = ready_now(&mut sub).await;
    assert!(
        events.iter().any(|e| e["type"] == "session.prompt_queued"),
        "{events:?}"
    );
    assert!(patches(&events, "lastSentAt").is_empty(), "{events:?}");

    // An answer is not a message; the prompt is read after it, in the same turn.
    let answer = Answer::Option {
        option_id: "allow".to_string(),
    };
    sessions.answer(&id, "g1-q1", answer).await.unwrap();
    let events = until_kind(&mut sub, "session.turn_ended").await;
    let sent = patches(&events, "lastSentAt");
    assert_eq!(sent.len(), 1, "{events:?}");
    let patch = sent[0];
    check_patch(&fx, patch);
    assert_eq!(patch["data"], json!({"lastSentAt": START + 15}));
    assert!(
        events.iter().any(|e| e["type"] == "session.user_message"),
        "{events:?}"
    );
    until_kind(&mut sub, "session.updated").await;

    // Refused by the agent: dropped, not sent.
    std::fs::write(&fx.script, "not json").unwrap();
    fx.clock.advance(5);
    let refused = sessions.prompt(&id, "refused", &[]).await;
    assert!(
        matches!(refused, Err(SessionError::AgentRejected(_))),
        "{refused:?}"
    );
    let events = ready_now(&mut sub).await;
    assert!(
        events.iter().any(|e| e["type"] == "session.prompt_dropped"),
        "{events:?}"
    );
    assert!(patches(&events, "lastSentAt").is_empty(), "{events:?}");
    assert_eq!(stored(&fx, &id)["lastSentAt"], START + 15);
    fx.write_script(script(rules));
}

/// A prompt sent while the agent works counts from when the agent read it.
#[tokio::test(start_paused = true)]
async fn last_sent_is_when_it_was_read() {
    let fx = Fixture::new();
    fx.write_script(script(json!({
        "prompts": [{"steps": [request("q1")]}],
        "answers": [{"steps": [turn_done()]}],
    })));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    until_kind(&mut sub, "session.request").await;

    fx.clock.advance(5);
    sessions.prompt(&id, "more", &[]).await.unwrap();
    assert_eq!(stored(&fx, &id)["lastSentAt"], START);
    fx.clock.advance(5);
    let answer = Answer::Option {
        option_id: "allow".to_string(),
    };
    sessions.answer(&id, "g1-q1", answer).await.unwrap();
    let patch = patch_of(&fx, &mut sub, "lastSentAt").await;
    assert_eq!(patch["data"], json!({"lastSentAt": START + 10}));
}

#[tokio::test(start_paused = true)]
async fn pin_and_unpin() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "ended", START - 10);
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;

    let view = sessions.set_pinned("01A", true).await.unwrap();
    assert_eq!(view.pinned_at, Some(START));
    let events = ready_now(&mut sub).await;
    assert_eq!(events.len(), 1, "{events:?}");
    check_patch(&fx, &events[0]);
    assert_eq!(events[0]["session"], "01A");
    assert_eq!(events[0]["data"], json!({"pinnedAt": START}));

    // Pinned already: its time stays, nothing goes out.
    fx.clock.advance(10);
    let view = sessions.set_pinned("01A", true).await.unwrap();
    assert_eq!(view.pinned_at, Some(START));
    assert_eq!(ready_now(&mut sub).await, Vec::<Value>::new());

    let view = sessions.set_pinned("01A", false).await.unwrap();
    assert_eq!(view.pinned_at, None);
    let events = ready_now(&mut sub).await;
    assert_eq!(events.len(), 1, "{events:?}");
    check_patch(&fx, &events[0]);
    assert_eq!(events[0]["data"], json!({"pinnedAt": null}));

    // Not pinned: nothing goes out.
    let view = sessions.set_pinned("01A", false).await.unwrap();
    assert_eq!(view.pinned_at, None);
    assert_eq!(ready_now(&mut sub).await, Vec::<Value>::new());

    for pinned in [true, false] {
        assert_eq!(
            sessions.set_pinned("nope", pinned).await,
            Err(SessionError::SessionNotFound)
        );
    }
    assert_eq!(ready_now(&mut sub).await, Vec::<Value>::new());
    // The session's time is not touched.
    assert_eq!(fx.rows()[0].4, START - 10);
}

#[tokio::test(start_paused = true)]
async fn seen_clears_once() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "done", START);
    fx.add_row("01B", &fx.ok, S2, "none", START);
    let done = |id: &str| {
        fx.conn()
            .execute("UPDATE sessions SET attention = 'done' WHERE id = ?1", [id])
            .unwrap();
    };
    done("01A");
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;

    sessions.mark_seen("01A").await.unwrap();
    let events = ready_now(&mut sub).await;
    assert_eq!(events.len(), 1, "{events:?}");
    check_patch(&fx, &events[0]);
    assert_eq!(events[0]["session"], "01A");
    assert_eq!(events[0]["data"], json!({"attention": null}));
    assert_eq!(attention_of(&sessions, "01A").await, None);

    // Seen again, or nothing to see: nothing goes out.
    sessions.mark_seen("01A").await.unwrap();
    sessions.mark_seen("01B").await.unwrap();
    assert_eq!(ready_now(&mut sub).await, Vec::<Value>::new());

    // Two at once: both fine, one message.
    done("01A");
    let (a, b) = tokio::join!(sessions.mark_seen("01A"), sessions.mark_seen("01A"));
    assert_eq!((a, b), (Ok(()), Ok(())));
    let events = ready_now(&mut sub).await;
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0]["data"], json!({"attention": null}));

    assert_eq!(
        sessions.mark_seen("nope").await,
        Err(SessionError::SessionNotFound)
    );
    assert_eq!(ready_now(&mut sub).await, Vec::<Value>::new());
}

#[tokio::test(start_paused = true)]
async fn reply_arrived_sets_done() {
    let fx = Fixture::new();
    let rules = json!({"prompts": [
        {"match": "go", "steps": [turn_done()]},
        {"match": "two", "steps": [
            ev("turn_ended", json!({"reason": "interrupted"})),
            ev("reply_arrived", json!({}))
        ]},
    ]});
    fx.write_script(script(rules));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    let patch = patch_of(&fx, &mut sub, "attention").await;
    assert_eq!(patch["data"], json!({"attention": "done"}));
    sessions.mark_seen(&id).await.unwrap();
    let patch = patch_of(&fx, &mut sub, "attention").await;
    assert_eq!(patch["data"], json!({"attention": null}));

    // An interrupted turn marks nothing: the `done` after it is the reply's.
    sessions.prompt(&id, "two", &[]).await.unwrap();
    until(&mut sub, "session.state", |e| {
        e["data"]["turnRunning"] == false
    })
    .await;
    let events = until(&mut sub, "session.patch", |e| {
        e["data"].get("attention").is_some()
    })
    .await;
    let patch = events.last().unwrap();
    check_patch(&fx, patch);
    assert_eq!(patch["data"], json!({"attention": "done"}));
    let mut events = events.clone();
    events.extend(until_kind(&mut sub, "session.updated").await);
    assert_eq!(events.last().unwrap()["data"]["attention"], "done");
    assert!(
        events
            .iter()
            .all(|e| e["type"] != "session.reply_arrived" && e["type"] != "session.state"),
        "{events:?}"
    );
    assert_eq!(attention_of(&sessions, &id).await, Some(Attention::Done));
}

#[tokio::test(start_paused = true)]
async fn reply_arrived_keeps_failed() {
    let fx = Fixture::new();
    let rules = json!({"prompts": [
        {"match": "go", "steps": [error_end()]},
        {"match": "two", "steps": [
            ev("turn_ended", json!({"reason": "interrupted"})),
            ev("reply_arrived", json!({}))
        ]},
    ]});
    fx.write_script(script(rules));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    let patch = patch_of(&fx, &mut sub, "attention").await;
    assert_eq!(patch["data"], json!({"attention": "failed"}));

    sessions.prompt(&id, "two", &[]).await.unwrap();
    let patch = patch_of(&fx, &mut sub, "attention").await;
    assert_eq!(patch["data"], json!({"attention": "failed"}));
    until_kind(&mut sub, "session.updated").await;
    assert_eq!(attention_of(&sessions, &id).await, Some(Attention::Failed));
}

/// A turn the agent starts by itself and ends well is a result to see, as one the Hub sent.
#[tokio::test(start_paused = true)]
async fn a_turn_the_agent_starts_sets_done() {
    let fx = Fixture::new();
    fx.write_script(script(on_prompt(json!([
        ev("turn_ended", json!({"reason": "interrupted"})),
        ev("turn_started", json!({})),
        turn_done()
    ]))));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let id = fx.create(&sessions, "go").await;
    let mut before = until_kind(&mut sub, "session.turn_started").await;
    before.extend(until_kind(&mut sub, "session.turn_started").await);
    assert!(patches(&before, "attention").is_empty(), "{before:?}");
    let patch = patch_of(&fx, &mut sub, "attention").await;
    assert_eq!(patch["session"], id.as_str());
    assert_eq!(patch["data"], json!({"attention": "done"}));
    assert_eq!(attention_of(&sessions, &id).await, Some(Attention::Done));
}
