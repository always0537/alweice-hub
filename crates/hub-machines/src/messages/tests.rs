use async_trait::async_trait;
use hub_live::caller::Caller;
use serde_json::json;
use tokio::sync::watch;

use super::*;

const MAY_BE_DONE: &str = "It may have been done.";
const WAIT: Duration = Duration::from_secs(75);

struct OwnedElsewhere;

#[async_trait]
impl SessionInbox for OwnedElsewhere {
    async fn owner_elsewhere(&self, _id: &str) -> Option<String> {
        Some("owner".to_string())
    }

    async fn deliver(&self, _id: &str, _mail: Mail) -> Result<(), InboxError> {
        Err(InboxError::StartedElsewhere)
    }

    async fn deliver_as(&self, _id: &str, _mail: Mail, _caller: Caller) -> Delivered {
        (Err(InboxError::StartedElsewhere), None)
    }

    fn is_owner(&self, _id: &str, _caller: &Caller) -> bool {
        true
    }
}

struct Fixture {
    messages: Arc<Messages>,
    relays: Relays,
    _dir: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let log = Log::new(dir.path());
        let relays = Relays::new(watch::channel(0).0, Duration::ZERO);
        let services = Arc::new(ServiceTools::new(log.clone()));
        let messages = Messages::new(log, relays.clone(), services, MAIL_WAIT, WAIT);
        messages.set_inbox(Arc::new(OwnedElsewhere));
        Fixture {
            messages: Arc::new(messages),
            relays,
            _dir: dir,
        }
    }

    async fn call(&self, tool: &'static str, is_taken: bool) -> String {
        let messages = self.messages.clone();
        let args = json!({"worker": "W"});
        let calling =
            tokio::spawn(async move { messages.call("S", tool, args, MAY_BE_DONE).await });
        tokio::time::sleep(Duration::from_secs(1)).await;
        for told in self.messages.requests().open() {
            let told: Value = serde_json::from_str(&told).unwrap();
            let id = Ulid::from_string(told["data"]["id"].as_str().unwrap()).unwrap();
            if is_taken {
                assert!(self.messages.requests().take(id).is_some());
            }
        }
        match calling.await.unwrap() {
            ToolOutcome::Err(why) => why,
            other => panic!("{other:?}"),
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_tool_whose_owner_took_it_and_went_silent_may_have_been_done() {
    let fixture = Fixture::new();
    let _relay = fixture.relays.connect();
    for tool in [SEND_MESSAGE, "create_worker", "stop_worker", "end_worker"] {
        assert_eq!(fixture.call(tool, true).await, MAY_BE_DONE);
    }
}

#[tokio::test(start_paused = true)]
async fn a_tool_nobody_took_was_not_done() {
    let fixture = Fixture::new();
    for tool in ["create_worker", "stop_worker", "end_worker"] {
        assert_eq!(fixture.call(tool, false).await, OWNER_AWAY);
    }
    let _relay = fixture.relays.connect();
    for tool in ["create_worker", "stop_worker", "end_worker"] {
        assert_eq!(fixture.call(tool, false).await, NO_ANSWER);
    }
    assert_eq!(fixture.call(SEND_MESSAGE, false).await, SEND_OWNER_AWAY);
}
