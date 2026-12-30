//! What this Hub does for `call_service` of a session of its own on another machine (PRD-72), whose
//! Hub is a fake one that asks as the test says, also what a real one would not. The calls between
//! two real Hubs are in hub-core (`services_remote`).

#![cfg(feature = "testing")]

mod common;

use std::sync::{Arc, Mutex};

use axum::extract::ws::{Message, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use common::machines::{connect_route, route_to};
use common::{JSON, TestCore, wait_until};
use hub_base::auth::sha256_hex;
use hub_base::tool::{Approved, Called, Decision, GivenService, Place, ToolOutcome};
use hub_machines::service_tools::ServiceCalls;
use serde_json::{Value, json};
use tokio::sync::{broadcast, watch};

/// What a call or a decision was asked for with, and the approval of a call.
type Made = (
    String,
    String,
    Place,
    String,
    Option<(Value, Option<Approved>)>,
);

/// Does every call; a decision is what the tool is called.
#[derive(Default)]
struct FakeCalls(Mutex<Vec<Made>>);

impl FakeCalls {
    fn made(&self) -> Vec<Made> {
        self.0.lock().unwrap().clone()
    }
}

#[async_trait::async_trait]
impl ServiceCalls for FakeCalls {
    fn tools(&self, _: &str) -> Vec<GivenService> {
        Vec::new()
    }

    async fn call(
        &self,
        machine: &str,
        session: &str,
        from: &Place,
        tool: &str,
        args: Value,
        approved: Option<Approved>,
    ) -> Called {
        let (machine, session, tool) = (machine.into(), session.into(), tool.to_string());
        let made = (machine, session, from.clone(), tool, Some((args, approved)));
        self.0.lock().unwrap().push(made);
        match approved {
            None => Called::Ask,
            Some(_) => Called::Done(ToolOutcome::Mcp {
                content: vec![json!({"type": "text", "text": "done"})],
                is_error: false,
            }),
        }
    }

    async fn decide(&self, machine: &str, session: &str, from: &Place, tool: &str) -> Decision {
        let made = (
            machine.into(),
            session.into(),
            from.clone(),
            tool.into(),
            None,
        );
        self.0.lock().unwrap().push(made);
        match tool {
            "go" => Decision::Go,
            "ask" => Decision::Ask,
            _ => Decision::Refused("no".to_string()),
        }
    }

    fn changed(&self) -> watch::Receiver<u64> {
        watch::channel(0).1
    }
}

const LAUNCH: &str = "the-launch";

/// The remote: what it asks for, by the id, and what it was answered.
#[derive(Clone)]
struct Remote {
    requests: Arc<Mutex<Vec<(String, Value)>>>,
    answers: Arc<Mutex<Vec<(String, Value)>>>,
    said: broadcast::Sender<Value>,
}

impl Remote {
    /// Says there is this request, and gives it to whoever fetches it.
    fn ask(&self, session: &str, args: Value) -> String {
        let mut requests = self.requests.lock().unwrap();
        let id = format!("01JF9QZZZZZZZZZZZZZZZZZZ{:02}", requests.len());
        let request = json!({"session": session, "tool": "call_service", "args": args});
        requests.push((id.clone(), request));
        let data = json!({"id": id, "owner": sha256_hex(LAUNCH)});
        self.said
            .send(json!({"type": "hub.request", "data": data}))
            .unwrap();
        id
    }

    fn answer_to(&self, id: &str) -> Option<Value> {
        let answers = self.answers.lock().unwrap();
        let answer = answers.iter().find(|(to, _)| to == id);
        answer.map(|(_, answer)| answer.clone())
    }

    fn answered(&self, args: Value) -> Value {
        let id = self.ask("S1", args);
        wait_until("the answer", || self.answer_to(&id).is_some());
        self.answer_to(&id).unwrap()
    }
}

/// A Hub whose machine `m1` is the remote, where the Hub's session `S1` runs.
fn with_remote(calls: Arc<FakeCalls>) -> (TestCore, Remote) {
    let a = common::start();
    {
        let _runtime = a.rt.enter();
        a.state().set_service_calls(calls);
    }
    let remote = Remote {
        requests: Arc::default(),
        answers: Arc::default(),
        said: broadcast::channel(16).0,
    };
    let session = json!({"id": "S1", "title": "", "agentName": "A", "cwd": "/w", "updatedAt": 1,
        "state": "running", "owner": sha256_hex(LAUNCH)});
    let list = json!({"sessions": [session], "seq": 0, "run": "R"});
    let started = || async {
        let launch = [("x-alweice-launch", format!("S1:{LAUNCH}"))];
        (StatusCode::CREATED, launch, Json(json!({"id": "S1"})))
    };
    let events = |State(remote): State<Remote>, upgrade: WebSocketUpgrade| async move {
        let mut said = remote.said.subscribe();
        upgrade.on_upgrade(move |mut socket| async move {
            let hello = json!({"machine": "local", "seq": 0, "type": "hello", "session": null,
                "data": {"run": "R"}});
            let mut next = Some(hello);
            while let Some(message) = next {
                let text = Message::Text(message.to_string().into());
                if socket.send(text).await.is_err() {
                    return;
                }
                next = said.recv().await.ok();
            }
        })
    };
    let fetched = |State(remote): State<Remote>, Path(id): Path<String>| async move {
        let requests = remote.requests.lock().unwrap();
        let request = requests.iter().find(|(known, _)| *known == id).unwrap();
        Json(request.1.clone())
    };
    let answered = |State(remote): State<Remote>, Path(id): Path<String>, body: Json<Value>| async move {
        remote.answers.lock().unwrap().push((id, body.0));
        Json(json!({}))
    };
    let app = Router::new()
        .route("/api/events", get(events))
        .route("/api/sessions", post(started).get(|| async { Json(list) }))
        .route("/api/hub-requests/{id}", get(fetched).post(answered))
        .with_state(remote.clone());
    let port = a.rt.block_on(async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        port
    });
    connect_route(&a, "m1", route_to(port, "t"));
    let headers = [("Authorization", &*a.bearer()), JSON];
    let path = "/api/machines/m1/api/sessions";
    let r = a.req("POST", path, &headers, Some("{}"));
    assert_eq!(r.status, 201, "{}", r.body);
    wait_until("the relay", || remote.said.receiver_count() == 1);
    (a, remote)
}

#[test]
fn a_call_is_done_and_answered() {
    let calls = Arc::new(FakeCalls::default());
    let (_a, remote) = with_remote(calls.clone());
    let from = json!({"agent": "x", "kind": "k", "project": "p"});
    let call = |approved: Value| json!({"tool": "t", "arguments": {"a": 1}, "approved": approved, "from": from});
    let mcp = json!({"content": [{"type": "text", "text": "done"}], "isError": false});
    let done = json!({"ok": true, "text": "", "mcp": mcp});
    assert_eq!(remote.answered(call(json!("once"))), done);
    assert_eq!(remote.answered(call(json!("session"))), done);
    let ask = json!({"ok": true, "text": "", "ask": true});
    assert_eq!(remote.answered(call(Value::Null)), ask);

    let decide = |tool: &str| remote.answered(json!({"tool": tool, "decide": true, "from": from}));
    assert_eq!(decide("go"), json!({"ok": true, "text": "", "go": true}));
    assert_eq!(decide("ask"), ask);
    assert_eq!(decide("off"), json!({"ok": false, "text": "no"}));

    let place = Place {
        agent: "x".to_string(),
        kind: "k".to_string(),
        project: Some("p".to_string()),
    };
    let made = |tool: &str, call: Option<Option<Approved>>| {
        let call = call.map(|approved| (json!({"a": 1}), approved));
        let (machine, session) = ("m1".to_string(), "S1".to_string());
        (machine, session, place.clone(), tool.to_string(), call)
    };
    let expected = [
        made("t", Some(Some(Approved::Once))),
        made("t", Some(Some(Approved::Session))),
        made("t", Some(None)),
        made("go", None),
        made("ask", None),
        made("off", None),
    ];
    assert_eq!(calls.made(), expected);
}

#[test]
fn a_call_that_must_not_be_done() {
    let calls = Arc::new(FakeCalls::default());
    let (_a, remote) = with_remote(calls.clone());
    let from = json!({"agent": "x", "kind": "k", "project": null});
    // The launch is of S1.
    let of_another = remote.ask("S2", json!({"tool": "t", "arguments": {}, "from": from}));

    let text = "This call could not be read. Update Alweice Hub on this machine.";
    let unreadable = json!({"ok": false, "text": text});
    for args in [
        json!({"tool": "t", "arguments": {}, "approved": "once"}),
        json!({"tool": "t", "decide": true}),
        json!({"tool": "t", "arguments": {}, "from": {"kind": "k", "project": null}}),
        json!({"tool": "t", "arguments": {}, "from": "x"}),
        json!({"tool": "t", "arguments": {}, "approved": "always", "from": from}),
        json!({"arguments": {}, "from": from}),
        json!([]),
    ] {
        assert_eq!(remote.answered(args.clone()), unreadable, "{args}");
    }
    assert_eq!(remote.answer_to(&of_another), None);
    assert!(calls.made().is_empty());
}
