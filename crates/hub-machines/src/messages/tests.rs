use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use hub_live::caller::Caller;
use hub_live::tool::{Called, Place};
use serde_json::json;
use tokio::sync::watch;
use tokio::time::Instant;

use super::*;
use crate::MachinesState;
use crate::machines::tests::{Harness, harness, row};
use crate::state::tests::state_with;

const MAY_BE_DONE: &str = "It may have been done.";
const WAIT: Duration = Duration::from_secs(75);

pub(crate) const LAUNCH: &str = "the-launch";

#[derive(Default)]
pub(crate) struct FakeInbox(Mutex<Vec<(String, String)>>, Mutex<Option<String>>);

impl FakeInbox {
    pub(crate) fn owned_by(&self, owner: Option<&str>) {
        *self.1.lock().unwrap() = owner.map(str::to_string);
    }

    pub(crate) fn delivered(&self) -> Vec<(String, String)> {
        self.0.lock().unwrap().clone()
    }
}

#[async_trait]
impl SessionInbox for FakeInbox {
    async fn owner_elsewhere(&self, _id: &str) -> Option<String> {
        self.1.lock().unwrap().clone()
    }

    async fn deliver(&self, id: &str, mail: Mail) -> Result<(), InboxError> {
        let mail = (id.to_string(), mail.text);
        self.0.lock().unwrap().push(mail);
        Ok(())
    }

    async fn deliver_as(&self, _id: &str, _mail: Mail, _caller: Caller) -> Delivered {
        (Err(InboxError::StartedElsewhere), None)
    }

    fn is_owner(&self, _id: &str, caller: &Caller) -> bool {
        let Caller::Elsewhere { launch, .. } = caller else {
            return false;
        };
        launch
            .as_ref()
            .is_some_and(|shown| shown.as_str() == LAUNCH)
    }
}

pub(crate) struct FakeSight {
    pub(crate) seen: Vec<InSight>,
    pub(crate) handed: Option<Handed>,
}

#[async_trait]
impl Sight for FakeSight {
    async fn seen_by(&self, _session: &str) -> Result<Vec<InSight>, InboxError> {
        Ok(self.seen.clone())
    }

    async fn reach(&self, _machine: &str, _within: Duration) -> Reached {
        Reached::Offline
    }

    async fn send(&self, _to: &str, _mail: &Mail, _within: Duration) -> Option<Handed> {
        self.handed.clone()
    }

    async fn call(&self, _session: &str, tool: &str, _args: &Value) -> Option<ToolOutcome> {
        let done = || ToolOutcome::Ok("By the team.".to_string());
        ["of_the_team", "of_both"].contains(&tool).then(done)
    }
}

pub(crate) struct FarSight {
    pub(crate) reached: Reached,
    pub(crate) takes: Duration,
    pub(crate) handed: Option<Handed>,
    is_up: AtomicBool,
    asked_for: Mutex<Vec<String>>,
}

impl FarSight {
    pub(crate) fn new(reached: Reached, takes: Duration, handed: Option<Handed>) -> Arc<FarSight> {
        Arc::new(FarSight {
            reached,
            takes,
            handed,
            is_up: AtomicBool::new(false),
            asked_for: Mutex::default(),
        })
    }

    pub(crate) fn asked_for(&self) -> Vec<String> {
        self.asked_for.lock().unwrap().clone()
    }

    fn note(&self, asked: String) {
        self.asked_for.lock().unwrap().push(asked);
    }
}

#[async_trait]
impl Sight for FarSight {
    async fn seen_by(&self, _session: &str) -> Result<Vec<InSight>, InboxError> {
        let far = InSight {
            reach: match self.is_up.load(Ordering::SeqCst) {
                true => Reach::Running,
                false => Reach::Offline,
            },
            on: Some("m1".to_string()),
            ..in_sight("FAR", 1)
        };
        Ok(vec![in_sight("ME", 2), far])
    }

    async fn reach(&self, machine: &str, within: Duration) -> Reached {
        self.note(format!("reach {machine} within {}", within.as_secs()));
        tokio::time::sleep(self.takes).await;
        let is_up = self.reached == Reached::Up;
        self.is_up.store(is_up, Ordering::SeqCst);
        self.reached
    }

    async fn send(&self, to: &str, _mail: &Mail, within: Duration) -> Option<Handed> {
        self.note(format!("send {to} within {}", within.as_secs()));
        self.handed.clone()
    }

    async fn call(&self, _session: &str, _tool: &str, _args: &Value) -> Option<ToolOutcome> {
        None
    }
}

struct FakeOwnerTools;

#[async_trait]
impl OwnerTools for FakeOwnerTools {
    async fn call(&self, session: &str, tool: &str, args: &Value) -> Option<ToolOutcome> {
        let done = || ToolOutcome::Ok(format!("{tool} by {session}: {args}"));
        ["of_the_owner", "of_both"].contains(&tool).then(done)
    }
}

pub(crate) fn in_sight(id: &str, updated_at: i64) -> InSight {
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

pub(crate) struct Hub {
    pub(crate) h: Harness,
    pub(crate) state: MachinesState,
    pub(crate) inbox: Arc<FakeInbox>,
}

impl Hub {
    pub(crate) async fn seeing(seen: Vec<InSight>) -> Hub {
        let handed = None;
        Hub::with(Arc::new(FakeSight { seen, handed })).await
    }

    pub(crate) async fn with(sight: Arc<dyn Sight>) -> Hub {
        let h = harness(vec![row("m1", 1)]);
        let state = state_with(&h, Arc::default()).await;
        let inbox: Arc<FakeInbox> = Arc::default();
        state.set_inbox(inbox.clone());
        state.set_sight(sight);
        Hub { h, state, inbox }
    }

    pub(crate) async fn send(&self, by: &str, to: &str) -> ToolOutcome {
        let args = json!({"session": to, "text": "hi"});
        let messages = &self.state.messages;
        messages.call(by, SEND_MESSAGE, args, UNKNOWN).await
    }
}

struct Fixture {
    messages: Arc<Messages>,
    inbox: Arc<FakeInbox>,
    relays: Relays,
    _dir: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Fixture {
        Fixture::owned_by(Some("owner".to_string()))
    }

    fn seeing(seen: Vec<InSight>, handed: Option<Handed>) -> Fixture {
        Fixture::with(Arc::new(FakeSight { seen, handed }))
    }

    fn with(sight: Arc<dyn Sight>) -> Fixture {
        let fixture = Fixture::owned_by(None);
        fixture.messages.set_sight(sight);
        fixture
    }

    fn owned_by(owner: Option<String>) -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let log = Log::new(dir.path());
        let relays = Relays::new(watch::channel(0).0, Duration::ZERO);
        let services = Arc::new(ServiceTools::new(log.clone()));
        let messages = Messages::new(log, relays.clone(), services, MAIL_WAIT, WAIT);
        let inbox: Arc<FakeInbox> = Arc::default();
        inbox.owned_by(owner.as_deref());
        messages.set_inbox(inbox.clone());
        Fixture {
            messages: Arc::new(messages),
            inbox,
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

fn keeping(seen: Vec<InSight>) -> (Messages, Arc<FakeInbox>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let log = Log::new(dir.path());
    let relays = Relays::new(watch::channel(0).0, Duration::ZERO);
    let services = Arc::new(ServiceTools::new(log.clone()));
    let messages = Messages::new(log, relays, services, MAIL_WAIT, WAIT);
    let inbox = Arc::new(FakeInbox::default());
    let is_elsewhere = seen.iter().any(|session| session.id == "ELSEWHERE");
    inbox.owned_by(is_elsewhere.then_some("owner"));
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

#[tokio::test]
async fn a_tool_the_team_does_not_know_goes_to_the_second_part() {
    let fixture = Fixture::seeing(vec![in_sight("S", 1)], None);
    let call = async |tool: &'static str| {
        let args = json!({"a": 1});
        fixture.messages.call("S", tool, args, NO_ANSWER).await
    };
    let ok = |text: &str| ToolOutcome::Ok(text.to_string());
    let unknown = |tool: &str| ToolOutcome::Err(format!("Unknown tool: {tool}"));
    assert_eq!(call("of_the_team").await, ok("By the team."));
    assert_eq!(call("of_the_owner").await, unknown("of_the_owner"));

    fixture.messages.set_owner_tools(Arc::new(FakeOwnerTools));
    assert_eq!(call("of_the_team").await, ok("By the team."));
    assert_eq!(call("of_both").await, ok("By the team."));
    let by_the_owner = ok("of_the_owner by S: {\"a\":1}");
    assert_eq!(call("of_the_owner").await, by_the_owner);
    assert_eq!(call("of_nobody").await, unknown("of_nobody"));
}

fn told(outcome: ToolOutcome) -> String {
    match outcome {
        ToolOutcome::Err(why) => why,
        other => panic!("{other:?}"),
    }
}

impl Fixture {
    async fn list_and_send(&self) -> [String; 2] {
        let messages = &self.messages;
        let list = messages.call("S", LIST_SESSIONS, json!({}), NO_ANSWER);
        let list = told(list.await);
        let args = json!({"session": "H", "text": "hi"});
        let sent = messages.call("S", SEND_MESSAGE, args, UNKNOWN);
        [list, told(sent.await)]
    }
}

#[tokio::test(start_paused = true)]
async fn without_a_relay_the_owner_is_not_connected() {
    let fixture = Fixture::new();
    let asked = Instant::now();
    let answers = fixture.list_and_send().await;
    assert_eq!(
        answers,
        [
            "The Hub that started this session is not connected.",
            "Not delivered: the Hub that started this session is not connected.",
        ]
    );
    assert_eq!(asked.elapsed(), Duration::ZERO);
}

#[tokio::test(start_paused = true)]
async fn a_request_nobody_fetches_was_surely_not_done() {
    let fixture = Fixture::new();
    let _of_another_hub = fixture.relays.connect();
    let asked = Instant::now();
    let answers = fixture.list_and_send().await;
    assert_eq!(
        answers,
        [
            "The Hub that started this session did not answer.",
            "Not delivered: the Hub that started this session is not connected.",
        ]
    );
    assert_eq!(asked.elapsed(), WAIT * 2);
    assert_eq!(fixture.inbox.delivered(), []);
    assert!(fixture.messages.requests().open().is_empty());
}

fn place() -> Place {
    Place {
        agent: "a1".to_string(),
        kind: "claude".to_string(),
        project: Some("p1".to_string()),
    }
}

fn service_call(messages: &Arc<Messages>) -> tokio::task::JoinHandle<Called> {
    let messages = messages.clone();
    tokio::spawn(async move {
        let (from, args) = (place(), json!({"key": "A-1"}));
        let called = messages.call_service("S", &from, "jira_read", args, None);
        called.await
    })
}

fn request_of(text: &str) -> (Ulid, String) {
    let told: Value = serde_json::from_str(text).unwrap();
    let id = Ulid::from_string(told["data"]["id"].as_str().unwrap()).unwrap();
    (id, told["data"]["owner"].as_str().unwrap().to_string())
}

#[tokio::test(start_paused = true)]
async fn when_the_owner_is_away() {
    let fixture = Fixture::new();
    let away = "The Hub that started this session is not connected.";
    let away = Called::Done(ToolOutcome::Err(away.to_string()));
    assert_eq!(service_call(&fixture.messages).await.unwrap(), away);
    let mut relay = fixture.relays.connect();
    assert_eq!(service_call(&fixture.messages).await.unwrap(), away);
    relay.said().await;

    let calling = service_call(&fixture.messages);
    let (id, _) = request_of(&relay.said().await);
    let from = json!({"agent": "a1", "kind": "claude", "project": "p1"});
    let args = json!({"tool": "jira_read", "arguments": {"key": "A-1"}, "approved": null,
        "from": from});
    let whole = json!({"session": "S", "tool": "call_service", "args": args});
    assert_eq!(fixture.messages.requests().take(id), Some(whole));
    let unknown = "It is not known whether this was done. Check before trying again.";
    let unknown = Called::Done(ToolOutcome::Err(unknown.to_string()));
    assert_eq!(calling.await.unwrap(), unknown);
}

#[tokio::test(start_paused = true)]
async fn the_owner_of_that_moment_is_asked() {
    let fixture = Fixture::new();
    let mut relay = fixture.relays.connect();
    for owner in ["the owner", "who took it over"] {
        fixture.inbox.owned_by(Some(owner));
        let calling = service_call(&fixture.messages);
        assert_eq!(request_of(&relay.said().await).1, owner);
        calling.await.unwrap();
        fixture.call(LIST_SESSIONS, false).await;
        assert_eq!(request_of(&relay.said().await).1, owner);
    }
}

fn ended(id: &str, updated_at: i64) -> InSight {
    InSight {
        reach: Reach::Ended,
        ..in_sight(id, updated_at)
    }
}

fn on_box_b(session: InSight) -> InSight {
    InSight {
        on: Some("b".to_string()),
        machine_name: "box-b".to_string(),
        ..session
    }
}

#[tokio::test]
async fn the_list_has_every_session_that_can_be_sent_to() {
    let away = InSight {
        reach: Reach::Offline,
        ..on_box_b(in_sight("AWAY", 1))
    };
    let seen = vec![
        in_sight("ME", 3),
        ended("OLD", 2),
        on_box_b(in_sight("X", 4)),
        on_box_b(ended("DONE", 5)),
        away,
    ];
    let fixture = Fixture::seeing(seen, None);
    let listed = fixture.messages.call("ME", LIST_SESSIONS, json!({}), "");
    let ToolOutcome::Ok(list) = listed.await else {
        panic!("no list");
    };
    let entry = |id: &str, machine: &str, state: &str| {
        json!({"id": id, "title": "T", "agent": "Work", "machine": machine, "folder": "/srv",
            "state": state, "you": id == "ME"})
    };
    let expected = [
        entry("DONE", "box-b", "ended"),
        entry("X", "box-b", "running"),
        entry("ME", "PC", "running"),
        entry("OLD", "PC", "ended"),
        entry("AWAY", "box-b", "offline"),
    ];
    let list: Value = serde_json::from_str(&list).unwrap();
    assert_eq!(list, json!({ "sessions": expected }));
}

#[tokio::test]
async fn a_message_only_goes_where_it_can_arrive() {
    let away = InSight {
        reach: Reach::Offline,
        ..on_box_b(in_sight("AWAY", 1))
    };
    let fixture = Fixture::seeing(vec![in_sight("ME", 2), ended("OLD", 1), away], None);
    let send = async |to: &str| {
        let args = json!({"session": to, "text": "hi"});
        let messages = &fixture.messages;
        messages.call("ME", SEND_MESSAGE, args, UNKNOWN).await
    };
    let offline = "Not delivered: the session's machine is offline.";
    assert_eq!(told(send("AWAY").await), offline);
    let no_such = "Not delivered: no such session in list_sessions.";
    assert_eq!(told(send("OF-ANOTHER-HUB").await), no_such);
    let own = "Not delivered: that is this session.";
    assert_eq!(told(send("ME").await), own);
    assert_eq!(fixture.inbox.delivered(), []);
    let delivered = ToolOutcome::Ok("Delivered to the session.".to_string());
    assert_eq!(send("OLD").await, delivered);
    let mail = ("OLD".to_string(), "hi".to_string());
    assert_eq!(fixture.inbox.delivered(), [mail]);
}

#[tokio::test(start_paused = true)]
async fn the_machine_of_an_offline_session_is_connected_first() {
    let offline = "Not delivered: the session's machine is offline.";
    let connecting = "Not delivered: Alweice Hub is still connecting to the session's machine. \
         Try again in a minute.";
    let ok = |text: &str| ToolOutcome::Ok(text.to_string());
    let err = |text: &str| ToolOutcome::Err(text.to_string());
    let in_team = "Delivered. list_sessions shows \"unread\" until it has read it.";
    for (handed, delivered) in [
        (None, "Delivered to the session."),
        (Some(Handed::Delivered), in_team),
    ] {
        for (reached, takes, told, given) in [
            (Reached::Up, 5, ok(delivered), Some(60)),
            (Reached::Up, 50, ok(delivered), Some(20)),
            (Reached::Offline, 5, err(offline), None),
            (Reached::StillTrying, 50, err(connecting), None),
        ] {
            let sight = FarSight::new(reached, Duration::from_secs(takes), handed.clone());
            let fixture = Fixture::with(sight.clone());
            let args = json!({"session": "FAR", "text": "hi"});
            let sent = fixture.messages.call("ME", SEND_MESSAGE, args, UNKNOWN);
            assert_eq!(sent.await, told, "{reached:?}");
            let mut asked_for = vec!["reach m1 within 50".to_string()];
            asked_for.extend(given.map(|within| format!("send FAR within {within}")));
            assert_eq!(sight.asked_for(), asked_for);
        }
    }
}
