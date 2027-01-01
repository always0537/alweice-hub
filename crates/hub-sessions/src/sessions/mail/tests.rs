use serde_json::{Value, json};

use crate::sessions::live::tests::{delay, live, subscribe, turn_done};
use crate::sessions::tests::START;
use crate::sessions::tests::team::{Rig, mail_of, new_script, plain_mail, until_event};
use crate::sessions::{Caller, Launch, SessionError};

const TEXT: &str = "測試跑完了嗎？\n\n- <b>one</b>";
const A_LONG_TIME: u64 = 1_000_000_000;

fn letter(text: &str) -> Value {
    plain_mail("01MB", text)
}

fn another_hub(launch: Option<&str>) -> Caller {
    Caller::Elsewhere {
        launch: launch.map(Launch::from_header),
        tools: None,
    }
}

fn answering() -> Value {
    new_script(json!({"prompts": [
        {"match": "long", "steps": [delay(A_LONG_TIME)]},
        {"steps": [turn_done()]},
    ]}))
}

fn with_start(changes: Value) -> Value {
    let mut start = changes;
    start["agentSessionId"] = Value::Null;
    live(start, json!({}))
}

fn mail_rig() -> Rig {
    let rig = Rig::new();
    rig.write_script(answering());
    rig
}

impl Rig {
    async fn deliver(&self, id: &str, text: &str) -> Result<(), SessionError> {
        self.sessions.deliver(id, mail_of(&letter(text))).await
    }

    async fn given_to(&self, id: &str) -> Vec<(String, String)> {
        let session = self.listed(id).await["agentSessionId"].take();
        let mut calls = self.calls();
        calls.retain(|call| {
            call["agentSessionId"] == session
                && (call["call"] == "prompt" || call["call"] == "add_prompt")
        });
        let text = |call: &Value, key: &str| call[key].as_str().unwrap().to_string();
        let given = calls.iter();
        given
            .map(|call| (text(call, "call"), text(call, "text")))
            .collect()
    }

    async fn an_ended_one(&self, script: Value) -> String {
        let id = self.quiet().await;
        self.end(&id).await;
        self.write_resumable(&id, script).await;
        id
    }
}

fn prompt(text: impl Into<String>) -> (String, String) {
    ("prompt".to_string(), text.into())
}

#[tokio::test(start_paused = true)]
async fn an_ended_session_is_started_for_the_mail() {
    let rig = mail_rig();
    let id = rig.an_ended_one(answering()).await;
    rig.deliver(&id, TEXT).await.unwrap();
    assert_eq!(rig.calls_named("start").len(), 2);
    let as_prompt = mail_of(&letter(TEXT)).to_prompt();
    assert_eq!(rig.given_to(&id).await, [prompt(as_prompt)]);
    let now = rig.listed(&id).await;
    assert_eq!(
        (&now["state"], &now["owner"]),
        (&json!("running"), &json!("self"))
    );
}

#[tokio::test(start_paused = true)]
async fn a_start_that_fails_loses_the_mail() {
    let rig = mail_rig();
    let error = json!({"error": {"kind": "protocol", "message": "boom"}});
    let id = rig.an_ended_one(with_start(error)).await;
    let failed = rig.deliver(&id, TEXT).await;
    let why = "Unexpected reply from the CLI: boom".to_string();
    assert_eq!(failed, Err(SessionError::AgentStartFailed(why)));

    rig.write_resumable(&id, answering()).await;
    rig.resume(&id).await;
    rig.tell(&id, "hi").await;
    assert_eq!(rig.given_to(&id).await, [prompt("hi")]);
    let typed = json!({"type": "user", "text": "hi"});
    assert_eq!(rig.users_items(&id).await, [typed]);
}

#[tokio::test(start_paused = true)]
async fn nothing_reaches_a_session_that_is_not_there_or_a_blank_mail() {
    let rig = mail_rig();
    let gone = rig.deliver("01NOPE", TEXT).await;
    assert_eq!(gone, Err(SessionError::SessionNotFound));
    let id = rig.an_ended_one(answering()).await;
    let blank = rig.deliver(&id, " \n").await;
    assert_eq!(blank, Err(SessionError::EmptyPrompt));
    assert_eq!(rig.calls_named("start").len(), 1);
}

#[tokio::test(start_paused = true)]
async fn an_agent_that_ends_right_then_did_not_get_the_mail() {
    let rig = mail_rig();
    let busy = rig.create("long").await;
    rig.wait_busy(&busy).await;
    let exited = json!({"error": {"kind": "exited"}});
    let rest = json!({"prompts": [exited], "addPrompts": [exited]});
    rig.write_script(new_script(rest));
    let ended = Err(SessionError::SessionEnded);
    assert_eq!(rig.deliver(&busy, TEXT).await, ended);
    let not_sent = json!({"type": "user", "text": TEXT, "sent": false, "mail": letter(TEXT)});
    assert_eq!(rig.users_items(&busy).await[1], not_sent);

    let idle = rig.quiet().await;
    assert_eq!(rig.deliver(&idle, TEXT).await, ended);
    assert_eq!(rig.users_items(&idle).await, [not_sent]);
    assert_eq!(rig.items(&idle).await["queued"], json!([]));
}

#[tokio::test(start_paused = true)]
async fn a_mail_is_told_from_what_the_user_typed_everywhere() {
    let rig = mail_rig();
    let id = rig.quiet().await;
    let mut sub = subscribe(&rig.sessions).await;
    let mut event = async |kind: &str| {
        let events = until_event(&mut sub, |e| e["type"] == kind).await;
        events.last().unwrap()["data"].clone()
    };
    let long = format!("long\n{TEXT}");
    rig.deliver(&id, &long).await.unwrap();
    let sent = json!({"queueId": "p1", "text": long, "mail": letter(&long)});
    assert_eq!(event("session.prompt_queued").await, sent);
    assert_eq!(event("session.user_message").await, sent);

    rig.write_script(new_script(json!({"addPrompts": [{"read": "never"}]})));
    rig.deliver(&id, TEXT).await.unwrap();
    let queued = json!({"queueId": "p2", "text": TEXT, "mail": letter(TEXT)});
    assert_eq!(event("session.prompt_queued").await, queued);
    assert_eq!(rig.items(&id).await["queued"], json!([queued]));

    rig.stop(&id).await;
    let dropped = event("session.prompt_dropped").await;
    assert_eq!(dropped, json!({"queueId": "p2"}));
    assert_eq!(
        rig.users_items(&id).await,
        [
            json!({"type": "user", "text": long, "mail": letter(&long)}),
            json!({"type": "user", "text": TEXT, "sent": false, "mail": letter(TEXT)}),
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn a_mail_is_not_the_last_thing_the_user_sent() {
    let rig = mail_rig();
    let id = rig.quiet().await;
    rig.deliver(&id, TEXT).await.unwrap();
    rig.wait_idle(&id).await;
    assert_eq!(rig.users_items(&id).await.len(), 1);
    assert_eq!(rig.listed(&id).await["lastSentAt"], Value::Null);

    rig.tell(&id, "hi").await;
    rig.wait_idle(&id).await;
    assert_eq!(rig.listed(&id).await["lastSentAt"], START);
    rig.fx.clock.advance(60);
    rig.deliver(&id, TEXT).await.unwrap();
    rig.wait_idle(&id).await;
    assert_eq!(rig.users_items(&id).await.len(), 3);
    assert_eq!(rig.listed(&id).await["lastSentAt"], START);
}

#[tokio::test(start_paused = true)]
async fn another_hub_gets_the_launch_of_a_session_started_for_its_mail() {
    let rig = mail_rig();
    let id = rig.an_ended_one(answering()).await;
    let deliver = async |launch: Option<&str>, text: &str| {
        let mail = mail_of(&letter(text));
        let caller = another_hub(launch);
        let (result, launch) = rig.sessions.deliver_as(&id, mail, caller).await;
        (result, launch.map(|launch| launch.as_str().to_string()))
    };
    let (sent, launch) = deliver(None, TEXT).await;
    assert_eq!(sent, Ok(()));
    assert_eq!(rig.given_to(&id).await.len(), 1);
    let launch = launch.expect("a launch");
    assert_eq!(deliver(Some(&launch), "more").await, (Ok(()), None));

    rig.end(&id).await;
    let refuses = json!({"prompts": [{"error": {"kind": "rejected", "message": "too busy"}}]});
    rig.write_resumable(&id, new_script(refuses)).await;
    let (refused, launch) = deliver(None, TEXT).await;
    assert_eq!(refused, Err(SessionError::AgentRejected("too busy".into())));
    let launch = launch.expect("a launch");
    rig.write_script(answering());
    assert_eq!(deliver(Some(&launch), TEXT).await, (Ok(()), None));
}

#[tokio::test(start_paused = true)]
async fn a_mail_of_a_stranger_changes_nothing() {
    let rig = mail_rig();
    let own = rig.quiet().await;
    let (agent, work) = (&rig.fx.ok.id, rig.fx.work_str());
    let started = rig.sessions.create_as(agent, &work, "", another_hub(None));
    let elsewhere = started.await.unwrap().0.id;
    let deliver = async |id: &str, launch: Option<&str>| {
        let caller = another_hub(launch);
        let sent = rig.sessions.deliver_as(id, mail_of(&letter(TEXT)), caller);
        let (result, launch) = sent.await;
        assert!(launch.is_none());
        result
    };
    let wrong = "0".repeat(64);
    for (id, launch) in [
        (&own, None),
        (&own, Some(wrong.as_str())),
        (&elsewhere, None),
        (&elsewhere, Some(&wrong)),
    ] {
        let refused = deliver(id, launch).await;
        assert_eq!(refused, Err(SessionError::StartedElsewhere));
    }
    let gone = deliver("01NOPE", None).await;
    assert_eq!(gone, Err(SessionError::SessionNotFound));
    assert_eq!(rig.given_to(&own).await, []);
    assert_eq!(rig.given_to(&elsewhere).await, []);

    rig.end(&own).await;
    let error = json!({"error": {"kind": "protocol", "message": "boom"}});
    rig.write_resumable(&own, with_start(error)).await;
    let failed = deliver(&own, None).await;
    let resumed = rig.sessions.resume(&own, None).await.map(|_| ());
    assert!(matches!(failed, Err(SessionError::AgentStartFailed(_))));
    assert_eq!(failed, resumed);
}
