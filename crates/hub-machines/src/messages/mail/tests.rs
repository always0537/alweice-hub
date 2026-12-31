use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::http::StatusCode;
use hub_live::caller::{LAUNCH_HEADER, Launch};

use super::*;
use crate::machines::tests::harness;
use crate::messages::{Delivered, SessionInbox};
use crate::state::tests::state_with;

const FROM_ANOTHER_HUB: Caller = Caller::Elsewhere {
    launch: None,
    tools: None,
};

struct FakeInbox {
    answer: Delivered,
    got: Mutex<Vec<(String, String)>>,
}

#[async_trait]
impl SessionInbox for FakeInbox {
    async fn owner_elsewhere(&self, _id: &str) -> Option<String> {
        None
    }

    async fn deliver(&self, _id: &str, _mail: Mail) -> Result<(), InboxError> {
        unreachable!("a mail of another Hub comes with its caller")
    }

    async fn deliver_as(&self, id: &str, mail: Mail, _caller: Caller) -> Delivered {
        self.got.lock().unwrap().push((id.to_string(), mail.text));
        self.answer.clone()
    }

    fn is_owner(&self, _id: &str, _caller: &Caller) -> bool {
        false
    }
}

struct Told {
    status: u16,
    body: Value,
    launch: Option<String>,
}

struct Rig {
    state: MachinesState,
    inbox: Arc<FakeInbox>,
}

impl Rig {
    async fn answering(answer: Delivered) -> Rig {
        let state = state_with(&harness(Vec::new()), Arc::default()).await;
        let got = Mutex::default();
        let inbox = Arc::new(FakeInbox { answer, got });
        state.set_inbox(inbox.clone());
        Rig { state, inbox }
    }

    async fn hand_in(&self, caller: Caller, body: impl ToString) -> Told {
        let (state, to) = (State(self.state.clone()), Path("S1".to_string()));
        let answer = mail(state, caller, to, Ok(Bytes::from(body.to_string()))).await;
        let launch = answer.headers().get(LAUNCH_HEADER);
        let launch = launch.map(|launch| launch.to_str().unwrap().to_string());
        let status = answer.status().as_u16();
        let body = axum::body::to_bytes(answer.into_body(), usize::MAX).await;
        Told {
            status,
            body: serde_json::from_slice(&body.unwrap()).unwrap(),
            launch,
        }
    }

    fn got(&self) -> Vec<(String, String)> {
        self.inbox.got.lock().unwrap().clone()
    }
}

fn from() -> Value {
    json!({"session": "01MB", "title": "Release", "agent": "Codex", "machine": "OFFICE-PC"})
}

fn body(text: &str) -> Value {
    json!({"id": Ulid::new().to_string(), "from": from(), "text": text})
}

fn without(key: &str) -> Value {
    let mut body = body("hi");
    body.as_object_mut().unwrap().remove(key);
    body
}

fn with(key: &str, value: Value) -> Value {
    let mut body = body("hi");
    body[key] = value;
    body
}

#[tokio::test]
async fn a_mail_that_is_not_one_reaches_no_session() {
    let rig = Rig::answering((Ok(()), None)).await;
    let r = rig.hand_in(Caller::Here, body("hi")).await;
    assert_eq!(
        (r.status, &r.body["error"]["code"]),
        (403, &json!("TOKEN_REQUIRED"))
    );
    for bad in [
        "not json".to_string(),
        "[]".to_string(),
        without("id").to_string(),
        with("id", json!("x")).to_string(),
        without("from").to_string(),
        with("from", json!({"title": "t"})).to_string(),
        without("text").to_string(),
        body(" ").to_string(),
        body(&"a".repeat(MAX_TEXT + 1)).to_string(),
    ] {
        let r = rig.hand_in(FROM_ANOTHER_HUB, &bad).await;
        let code = &r.body["error"]["code"];
        assert_eq!((r.status, code), (400, &json!("BAD_REQUEST")), "{bad:.80}");
    }
    assert_eq!(rig.got(), []);

    let most = "a".repeat(MAX_TEXT);
    let r = rig.hand_in(FROM_ANOTHER_HUB, body(&most)).await;
    assert_eq!((r.status, r.body), (200, json!({})));
    assert_eq!(rig.got(), [("S1".to_string(), most)]);
}

#[tokio::test]
async fn the_launch_comes_with_the_answer() {
    let launch = || Some(Launch::from_header("the-launch"));
    let shown = Some("S1:the-launch");
    let too_busy = InboxError::Refused {
        status: StatusCode::FAILED_DEPENDENCY,
        code: "AGENT_REJECTED",
        message: "too busy".to_string(),
    };
    for (answer, status, code, told) in [
        ((Ok(()), launch()), 200, None, shown),
        (
            (Err(too_busy), launch()),
            424,
            Some("AGENT_REJECTED"),
            shown,
        ),
        (
            (Err(InboxError::StartedElsewhere), None),
            409,
            Some("STARTED_ELSEWHERE"),
            None,
        ),
        (
            (Err(InboxError::SessionNotFound), None),
            404,
            Some("SESSION_NOT_FOUND"),
            None,
        ),
    ] {
        let rig = Rig::answering(answer).await;
        let r = rig.hand_in(FROM_ANOTHER_HUB, body("hi")).await;
        assert_eq!((r.status, r.body["error"]["code"].as_str()), (status, code));
        assert_eq!(r.launch.as_deref(), told);
    }
}
