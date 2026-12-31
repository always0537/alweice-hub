use std::sync::Arc;

use hub_base::auth::sha256_hex;
use hub_base::paths::PathRules;
use hub_live::caller::Launch;
use hub_live::tool::{AgentTool, Called, Place, ToolContext};
use tokio::task::JoinHandle;

use super::*;
use crate::launches::Kind;
use crate::machines::tests::m1;
use crate::messages::tests::{Hub, LAUNCH, in_sight};
use crate::messages::{InSight, ListSessions, SendMessage};
use crate::service_tools::tests::FakeCalls;
use crate::state::tests::{answer_of, refused};
use crate::testing::remote::{Answer as Reply, FakeRemote, serve};

fn read(body: &Value) -> Result<Value, ApiError> {
    Answer::read(body.as_object().unwrap()).map(Answer::into_body)
}

#[test]
fn an_answer_is_read_as_it_was_written() {
    let mcp = json!({"content": [{"type": "text", "text": "t"}], "isError": true});
    for body in [
        json!({"ok": true, "text": "t"}),
        json!({"ok": false, "text": "t"}),
        json!({"ok": true, "text": "", "mcp": mcp}),
        json!({"ok": true, "text": "", "ask": true}),
        json!({"ok": true, "text": "", "go": true}),
    ] {
        assert_eq!(read(&body).unwrap(), body);
    }
    for mcp in [json!({"content": []}), json!({"isError": true}), json!("t")] {
        assert!(read(&json!({"ok": true, "text": "", "mcp": mcp})).is_err());
    }
}

fn owner() -> Caller {
    Caller::Elsewhere {
        launch: Some(Launch::from_header(LAUNCH)),
        tools: None,
    }
}

async fn owned_elsewhere() -> Hub {
    let hub = Hub::seeing(Vec::new()).await;
    hub.inbox.owned_by(Some(&sha256_hex(LAUNCH)));
    hub
}

fn id_in(told: &str) -> String {
    let told: Value = serde_json::from_str(told).unwrap();
    let id = told["data"]["id"].as_str().unwrap().to_string();
    let data = json!({"id": id, "owner": sha256_hex(LAUNCH)});
    assert_eq!(told, json!({"type": "hub.request", "data": data}));
    id
}

impl Hub {
    fn calls(&self, tool: impl AgentTool + 'static, args: Value) -> JoinHandle<ToolOutcome> {
        let ctx = ToolContext {
            session: "S".to_string(),
            cwd: self.h.dir.path().to_path_buf(),
            data_dir: self.h.dir.path().to_path_buf(),
        };
        tokio::spawn(async move { tool.call(&ctx, args).await })
    }

    async fn fetched(&self, id: &str) -> (u16, Value) {
        let state = State(self.state.clone());
        answer_of(fetch(state, owner(), Path(id.to_string())).await).await
    }

    async fn answered(&self, id: &str, body: String) -> (u16, Value) {
        let (state, body) = (State(self.state.clone()), Ok(Bytes::from(body)));
        answer_of(answer(state, owner(), Path(id.to_string()), body).await).await
    }
}

#[tokio::test(start_paused = true)]
async fn a_request_fetched_but_not_answered_may_have_been_done() {
    let hub = owned_elsewhere().await;
    let mut relay = hub.state.relays.connect();
    let messages = hub.state.messages.clone();
    let unknown = "It is not known whether the message was delivered. Do not send it again \
                   without checking.";
    let no_answer = "The Hub that started this session did not answer.";
    let mail = json!({"session": "01MB", "text": "hi"});
    for (tool, args, told) in [
        ("send_message", mail, unknown),
        ("list_sessions", json!({}), no_answer),
    ] {
        let calling = match tool {
            "send_message" => hub.calls(SendMessage(messages.clone()), args.clone()),
            _ => hub.calls(ListSessions(messages.clone()), args.clone()),
        };
        let id = id_in(&relay.said().await);
        let whole = json!({"session": "S", "tool": tool, "args": args});
        assert_eq!(hub.fetched(&id).await, (200, whole));
        let outcome = calling.await.unwrap();
        assert_eq!(outcome, ToolOutcome::Err(told.to_string()));
        let gone = refused(404, "NOT_FOUND", &ApiError::not_found().message);
        let late = r#"{"ok":true,"text":"t"}"#.to_string();
        assert_eq!(hub.answered(&id, late).await, gone);
    }
}

const ID: &str = "01JF9QZZZZZZZZZZZZZZZZZZZZ";

async fn asking_for(request: Value) -> FakeRemote {
    serve(move |seen, _| match seen.method.as_str() {
        "GET" => Reply::json(200, &request.to_string()),
        _ => Reply::json(200, "{}"),
    })
    .await
}

async fn handed_in_by(hub: &Hub, tool: &str, args: Value) -> String {
    let remote = asking_for(json!({"session": "S1", "tool": tool, "args": args})).await;
    hub.h.connect_to("m1", &remote).await;
    let launch = format!("S1:{LAUNCH}");
    let launches = hub.h.machines.launches();
    launches.keep(&m1(), Kind::Session, &launch).await;
    let data = json!({"id": ID, "owner": sha256_hex(LAUNCH)});
    hub.state.messages.requested("m1", &data);
    let answered = async {
        loop {
            let seen = remote.seen_at(&format!("{REQUESTS_PATH}/{ID}"));
            if let Some(answer) = seen.into_iter().find(|seen| seen.method == "POST") {
                return answer.body;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let within = Duration::from_secs(20);
    tokio::time::timeout(within, answered)
        .await
        .expect("an answer")
}

#[tokio::test]
async fn a_large_answer_comes_whole() {
    let text = "字".repeat(300 * 1024);
    let content = vec![json!({"type": "text", "text": text})];
    let given = ToolOutcome::Mcp {
        content,
        is_error: false,
    };
    let here = Hub::seeing(Vec::new()).await;
    let calls = FakeCalls::answering(Called::Done(given.clone()));
    here.state.services.set_calls(Arc::new(calls));
    let from = Place {
        agent: "a1".to_string(),
        kind: "claude".to_string(),
        project: None,
    };
    let args = json!({"tool": "jira_read", "arguments": {}, "approved": null, "from": from});
    let body = handed_in_by(&here, "call_service", args).await;
    assert!(body.len() > 900 * 1024);
    let rules = PathRules::new(crate::rules());
    let limit = rules.limit_of_request(&format!("{REQUESTS_PATH}/{ID}"));
    assert!(body.len() <= limit);

    let there = owned_elsewhere().await;
    let mut relay = there.state.relays.connect();
    let messages = there.state.messages.clone();
    let calling = tokio::spawn(async move {
        let called = messages.call_service("S1", &from, "jira_read", json!({}), None);
        called.await
    });
    let id = id_in(&relay.said().await);
    assert_eq!(there.answered(&id, body).await, (200, json!({})));
    assert!(calling.await.unwrap() == Called::Done(given));
}

#[tokio::test]
async fn a_long_list_comes_whole() {
    let folder = "a folder with a long name/".repeat(8);
    let many = (0..500).map(|n| InSight {
        cwd: folder.clone(),
        ..in_sight(&format!("S{n:03}"), 1)
    });
    let here = Hub::seeing(many.collect()).await;
    let body = handed_in_by(&here, "list_sessions", json!({})).await;
    assert!(body.len() > 100 * 1024);

    let there = owned_elsewhere().await;
    let mut relay = there.state.relays.connect();
    let calling = there.calls(ListSessions(there.state.messages.clone()), json!({}));
    let id = id_in(&relay.said().await);
    assert_eq!(there.answered(&id, body).await, (200, json!({})));
    let ToolOutcome::Ok(list) = calling.await.unwrap() else {
        panic!("no list");
    };
    let list: Value = serde_json::from_str(&list).unwrap();
    let sessions = list["sessions"].as_array().unwrap();
    assert_eq!(sessions.len(), 500);
    assert!(sessions.iter().all(|session| session["folder"] == *folder));
}
