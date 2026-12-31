use async_trait::async_trait;
use hub_live::caller::Caller;
use serde_json::json;
use tokio::sync::watch;

use super::*;

const MAY_BE_DONE: &str = "It may have been done.";
const WAIT: Duration = Duration::from_secs(75);

struct FakeInbox {
    owner: Option<String>,
}

#[async_trait]
impl SessionInbox for FakeInbox {
    async fn owner_elsewhere(&self, _id: &str) -> Option<String> {
        self.owner.clone()
    }

    async fn deliver(&self, _id: &str, _mail: Mail) -> Result<(), InboxError> {
        Ok(())
    }

    async fn deliver_as(&self, _id: &str, _mail: Mail, _caller: Caller) -> Delivered {
        (Err(InboxError::StartedElsewhere), None)
    }

    fn is_owner(&self, _id: &str, _caller: &Caller) -> bool {
        true
    }
}

struct FakeSight {
    seen: Vec<InSight>,
    handed: Option<Handed>,
}

#[async_trait]
impl Sight for FakeSight {
    async fn seen_by(&self, _session: &str) -> Result<Vec<InSight>, InboxError> {
        Ok(self.seen.clone())
    }

    async fn send(&self, _to: &str, _mail: &Mail) -> Option<Handed> {
        self.handed.clone()
    }

    async fn call(&self, _session: &str, _tool: &str, _args: &Value) -> Option<ToolOutcome> {
        None
    }
}

fn in_sight(id: &str, updated_at: i64) -> InSight {
    InSight {
        id: id.to_string(),
        title: "T".to_string(),
        agent_name: "Work".to_string(),
        cwd: "/srv".to_string(),
        updated_at,
        reach: Reach::Running,
        on: None,
        machine_name: "PC".to_string(),
        is_worker: false,
        is_lead: false,
        unread: 0,
        is_run_elsewhere: false,
    }
}

struct Fixture {
    messages: Arc<Messages>,
    relays: Relays,
    _dir: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Fixture {
        Fixture::owned_by(Some("owner".to_string()))
    }

    fn seeing(seen: Vec<InSight>, handed: Option<Handed>) -> Fixture {
        let fixture = Fixture::owned_by(None);
        let sight = FakeSight { seen, handed };
        fixture.messages.set_sight(Arc::new(sight));
        fixture
    }

    fn owned_by(owner: Option<String>) -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let log = Log::new(dir.path());
        let relays = Relays::new(watch::channel(0).0, Duration::ZERO);
        let services = Arc::new(ServiceTools::new(log.clone()));
        let messages = Messages::new(log, relays.clone(), services, MAIL_WAIT, WAIT);
        messages.set_inbox(Arc::new(FakeInbox { owner }));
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

#[tokio::test]
async fn only_a_team_adds_fields_to_the_list() {
    let worker = InSight {
        is_worker: true,
        unread: 1,
        ..in_sight("W", 2)
    };
    let lead = InSight {
        is_lead: true,
        ..in_sight("L", 1)
    };
    let fixture = Fixture::seeing(vec![in_sight("S", 3), worker, lead], None);
    let listed = fixture.messages.call("S", LIST_SESSIONS, json!({}), "");
    let rest = r#""title":"T","agent":"Work","machine":"PC","folder":"/srv","state":"running""#;
    let list = format!(
        r#"{{"sessions":[{{"id":"S",{rest},"you":true}},{{"id":"W",{rest},"you":false,"worker":true,"unread":1}},{{"id":"L",{rest},"you":false,"lead":true}}]}}"#
    );
    assert_eq!(listed.await, ToolOutcome::Ok(list));
}

#[tokio::test]
async fn a_message_in_a_team_is_answered_in_its_own_words() {
    let read = "Delivered. list_sessions shows \"unread\" until it has read it.";
    let refused = Handed::Refused("The plan is almost used up.".to_string());
    for (handed, told) in [
        (None, Ok("Delivered to the session.")),
        (Some(Handed::Delivered), Ok(read)),
        (
            Some(refused),
            Err("Not delivered: The plan is almost used up."),
        ),
        (
            Some(Handed::Offline),
            Err("Not delivered: the session's machine is offline."),
        ),
        (Some(Handed::Unknown), Err(UNKNOWN)),
    ] {
        let fixture = Fixture::seeing(vec![in_sight("S", 2), in_sight("W", 1)], handed);
        let args = json!({"session": "W", "text": "hi"});
        let told = match told {
            Ok(text) => ToolOutcome::Ok(text.to_string()),
            Err(text) => ToolOutcome::Err(text.to_string()),
        };
        let sent = fixture.messages.call("S", SEND_MESSAGE, args, UNKNOWN);
        assert_eq!(sent.await, told);
    }
}

#[tokio::test]
async fn a_message_does_not_start_a_session_whose_team_another_hub_runs() {
    let refused = "Not delivered: That session's team is run by another Hub.";
    for handed in [None, Some(Handed::Delivered)] {
        for on in [None, Some("m1".to_string())] {
            let in_team_elsewhere = |id: &str, reach: Reach| InSight {
                reach,
                on: on.clone(),
                is_run_elsewhere: true,
                ..in_sight(id, 1)
            };
            let seen = vec![
                in_sight("S", 2),
                in_team_elsewhere("ENDED", Reach::Ended),
                in_team_elsewhere("RUNS", Reach::Running),
                InSight {
                    reach: Reach::Ended,
                    ..in_sight("OURS", 1)
                },
            ];
            let fixture = Fixture::seeing(seen, handed.clone());
            let send = async |to: &str| {
                let args = json!({"session": to, "text": "hi"});
                let messages = &fixture.messages;
                messages.call("S", SEND_MESSAGE, args, UNKNOWN).await
            };
            assert_eq!(send("ENDED").await, ToolOutcome::Err(refused.to_string()));
            for to in ["RUNS", "OURS"] {
                assert!(matches!(send(to).await, ToolOutcome::Ok(_)), "{to}");
            }
        }
    }
}
