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

#[derive(Default)]
struct KeepingInbox(std::sync::Mutex<Vec<(String, String)>>);

#[async_trait]
impl SessionInbox for KeepingInbox {
    async fn owner_elsewhere(&self, id: &str) -> Option<String> {
        (id == "ELSEWHERE").then(|| "owner".to_string())
    }

    async fn deliver(&self, id: &str, mail: Mail) -> Result<(), InboxError> {
        self.0.lock().unwrap().push((id.to_string(), mail.text));
        Ok(())
    }

    async fn deliver_as(&self, _id: &str, _mail: Mail, _caller: Caller) -> Delivered {
        unreachable!("the agents of this machine are no other Hub")
    }

    fn is_owner(&self, _id: &str, _caller: &Caller) -> bool {
        true
    }
}

fn keeping(seen: Vec<InSight>) -> (Messages, Arc<KeepingInbox>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let log = Log::new(dir.path());
    let relays = Relays::new(watch::channel(0).0, Duration::ZERO);
    let services = Arc::new(ServiceTools::new(log.clone()));
    let messages = Messages::new(log, relays, services, MAIL_WAIT, WAIT);
    let inbox = Arc::new(KeepingInbox::default());
    messages.set_inbox(inbox.clone());
    let handed = None;
    messages.set_sight(Arc::new(FakeSight { seen, handed }));
    (messages, inbox, dir)
}

#[tokio::test]
async fn a_message_may_have_64_kb() {
    let (messages, inbox, _dir) = keeping(vec![in_sight("S", 2), in_sight("TO", 1)]);
    let send = async |text: &str| {
        let args = json!({"session": "TO", "text": text});
        messages.call("S", SEND_MESSAGE, args, UNKNOWN).await
    };
    let most = "\u{1}".repeat(64 * 1024);
    let delivered = ToolOutcome::Ok("Delivered to the session.".to_string());
    assert_eq!(send(&most).await, delivered);
    let more = format!("{}字", "a".repeat(64 * 1024 - 2));
    let too_long = "Not delivered: the message is too long (64 KB at most).";
    assert_eq!(send(&more).await, ToolOutcome::Err(too_long.to_string()));
    assert_eq!(*inbox.0.lock().unwrap(), [("TO".to_string(), most)]);
}

#[tokio::test]
async fn an_agent_sees_the_sessions_it_can_send_to() {
    let named = |id: &str, title: &str, updated_at: i64, reach: Reach| InSight {
        title: title.to_string(),
        reach,
        ..in_sight(id, updated_at)
    };
    let (messages, ..) = keeping(vec![
        named("1", "ended", 1, Reach::Ended),
        named("2", "", 2, Reach::Ended),
        named("3", "", 3, Reach::Running),
        named("4", "long \"quoted\"", 3, Reach::Running),
    ]);
    let entry = |id: &str, title: &str, state: &str, you: bool| {
        let title = json!(title);
        format!(
            r#"{{"id":"{id}","title":{title},"agent":"Work","machine":"PC","folder":"/srv","state":"{state}","you":{you}}}"#
        )
    };
    let newest_first = [
        entry("4", "long \"quoted\"", "running", false),
        entry("3", "", "running", true),
        entry("2", "", "ended", false),
        entry("1", "ended", "ended", false),
    ];
    let list = format!(r#"{{"sessions":[{}]}}"#, newest_first.join(","));
    let listed = messages.call("3", LIST_SESSIONS, json!({}), NO_ANSWER);
    assert_eq!(listed.await, ToolOutcome::Ok(list));
}

#[tokio::test]
async fn the_tools_need_the_hub_that_owns_the_session() {
    let (messages, inbox, _dir) = keeping(vec![in_sight("ELSEWHERE", 2), in_sight("TO", 1)]);
    let away = "The Hub that started this session is not connected.";
    let list = messages.call("ELSEWHERE", LIST_SESSIONS, json!({}), NO_ANSWER);
    assert_eq!(list.await, ToolOutcome::Err(away.to_string()));
    let args = json!({"session": "TO", "text": "hi"});
    let sent = messages.call("ELSEWHERE", SEND_MESSAGE, args, UNKNOWN);
    let not_delivered =
        "Not delivered: the Hub that started this session is not connected.".to_string();
    assert_eq!(sent.await, ToolOutcome::Err(not_delivered));
    assert!(inbox.0.lock().unwrap().is_empty());
}
