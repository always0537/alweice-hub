use hub_base::auth::sha256_hex;
use hub_base::testing::{Resp, assert_error};
use serde_json::{Value, json};

use crate::sessions::live::tests::{delay, live, on_prompt, subscribe};
use crate::sessions::tests::app::{App, By, TOKEN_ALONE, launch_of};
use crate::sessions::tests::team::{Rig, until_event};

const ELSEWHERE: &str = "This session was started by another Hub.";

struct Started {
    id: String,
    view: Value,
    launch: Option<String>,
}

impl Started {
    fn of(r: &Resp, status: u16) -> Started {
        assert_eq!(r.status, status, "{}", r.body);
        let view = r.json();
        let id = view["id"].as_str().unwrap().to_string();
        let launch = launch_of(r).map(|(session, launch)| {
            assert_eq!(session, id);
            let is_hex = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
            assert!(launch.len() == 64 && launch.bytes().all(is_hex), "{launch}");
            launch.to_string()
        });
        Started { id, view, launch }
    }

    fn launch(&self) -> &str {
        self.launch.as_deref().expect("a launch")
    }

    fn by_its_launch(&self) -> By<'_> {
        By::Token(Some(self.launch()))
    }
}

struct Hub {
    rig: Rig,
    app: App,
    cookie: String,
}

fn in_a_long_turn(start: Value) -> Value {
    let mut start = start;
    start["agentSessionId"] = Value::Null;
    live(start, on_prompt(json!([delay(1_000_000_000)])))
}

impl Hub {
    async fn new() -> Hub {
        let rig = Rig::new();
        rig.write_script(in_a_long_turn(json!({})));
        let app = rig.app().await;
        let cookie = rig.sign_in(&app).await;
        Hub { rig, app, cookie }
    }

    fn page(&self) -> By<'_> {
        By::Page(&self.cookie)
    }

    async fn ask_to_start(&self, by: By<'_>, text: &str) -> Resp {
        let (agent, work) = (&self.rig.fx.ok.id, self.rig.fx.work_str());
        let body = json!({"agentId": agent, "cwd": work, "text": text});
        self.app.ask(by, "POST", "/api/sessions", Some(&body)).await
    }

    async fn start(&self, by: By<'_>, text: &str) -> Started {
        Started::of(&self.ask_to_start(by, text).await, 201)
    }

    async fn post(&self, by: By<'_>, id: &str, what: &str, body: &Value) -> Resp {
        let path = format!("/api/sessions/{id}/{what}");
        self.app.ask(by, "POST", &path, Some(body)).await
    }

    async fn resume(&self, by: By<'_>, id: &str) -> Resp {
        self.post(by, id, "resume", &json!({})).await
    }

    async fn take_over(&self, by: By<'_>, id: &str) -> Resp {
        self.post(by, id, "take-over", &json!({})).await
    }

    async fn end(&self, started: &Started) {
        self.rig.end(&started.id).await;
        let script = in_a_long_turn(json!({}));
        self.rig.write_resumable(&started.id, script).await;
    }

    async fn owner(&self, id: &str) -> Value {
        let session = self.rig.listed(id).await;
        session.get("owner").expect("an owner").clone()
    }

    fn starts(&self) -> usize {
        self.rig.calls_named("start").len()
    }
}

#[tokio::test(start_paused = true)]
async fn a_session_started_from_the_page_is_the_hubs_own() {
    let hub = Hub::new().await;
    let started = hub.start(hub.page(), "").await;
    assert_eq!(started.launch, None);
    assert_eq!(started.view["owner"], "self");
    assert_eq!(hub.owner(&started.id).await, "self");

    hub.end(&started).await;
    let again = Started::of(&hub.resume(hub.page(), &started.id).await, 200);
    assert_eq!(again.launch, None);
    assert_eq!(again.view["owner"], "self");
    assert_eq!(hub.owner(&started.id).await, "self");
}

#[tokio::test(start_paused = true)]
async fn a_session_started_with_the_token_gives_a_launch() {
    let hub = Hub::new().await;
    let started = hub.start(TOKEN_ALONE, "").await;
    let owner = sha256_hex(started.launch());
    assert_eq!(started.view["owner"], owner);
    assert_eq!(hub.owner(&started.id).await, owner);

    hub.end(&started).await;
    let resumed = hub.resume(started.by_its_launch(), &started.id).await;
    let again = Started::of(&resumed, 200);
    assert_ne!(again.launch(), started.launch());
    let owner = sha256_hex(again.launch());
    assert_eq!(again.view["owner"], owner);
    assert_eq!(hub.owner(&started.id).await, owner);
}

#[tokio::test(start_paused = true)]
async fn a_start_that_fails_gives_no_launch() {
    let hub = Hub::new().await;
    let started = hub.start(TOKEN_ALONE, "").await;
    hub.end(&started).await;
    let error = json!({"error": {"kind": "protocol", "message": "boom"}});
    let script = in_a_long_turn(error);
    hub.rig.write_resumable(&started.id, script).await;

    let resumed = hub.resume(TOKEN_ALONE, &started.id).await;
    let created = hub.ask_to_start(TOKEN_ALONE, "").await;
    for r in [resumed, created] {
        assert_eq!((r.status, r.code().as_str()), (424, "AGENT_START_FAILED"));
        assert_eq!(launch_of(&r), None);
    }
    assert_eq!(hub.owner(&started.id).await, Value::Null);
}

#[tokio::test(start_paused = true)]
async fn resuming_a_running_session_is_for_its_owner() {
    let hub = Hub::new().await;
    let own = hub.start(hub.page(), "").await;
    let other = hub.start(TOKEN_ALONE, "").await;
    let starts = hub.starts();

    for (started, by) in [(&own, hub.page()), (&other, other.by_its_launch())] {
        let again = Started::of(&hub.resume(by, &started.id).await, 200);
        assert_eq!(again.launch, None);
        assert_eq!(again.view["owner"], started.view["owner"]);
    }
    let wrong = "0".repeat(64);
    for (started, by) in [
        (&own, TOKEN_ALONE),
        (&own, other.by_its_launch()),
        (&other, hub.page()),
        (&other, TOKEN_ALONE),
        (&other, By::Token(Some(&wrong))),
    ] {
        let r = hub.resume(by, &started.id).await;
        assert_error(&r, 409, "STARTED_ELSEWHERE", ELSEWHERE);
        assert_eq!(launch_of(&r), None);
        assert_eq!(hub.owner(&started.id).await, started.view["owner"]);
    }
    assert_eq!(hub.starts(), starts);
}

#[tokio::test(start_paused = true)]
async fn taking_over_changes_the_owner_and_nothing_else() {
    let hub = Hub::new().await;
    let started = hub.start(hub.page(), "hi").await;
    let id = &started.id;
    hub.rig.wait_busy(id).await;
    let starts = hub.starts();
    let mut sub = subscribe(&hub.rig.sessions).await;
    let mut updated = async |owner: Option<&str>| {
        let events = until_event(&mut sub, |e| {
            let is_wanted = owner.is_none_or(|owner| e["data"]["owner"] == owner);
            e["type"] == "session.updated" && e["session"] == id.as_str() && is_wanted
        });
        events.await.pop().unwrap()["data"]["owner"].take()
    };

    let taken = Started::of(&hub.take_over(TOKEN_ALONE, id).await, 200);
    let owner = sha256_hex(taken.launch());
    assert_eq!(taken.view["owner"], owner);
    assert_eq!(hub.owner(id).await, owner);
    updated(Some(&owner)).await;

    let again = hub.take_over(taken.by_its_launch(), id).await;
    let again = Started::of(&again, 200);
    assert_eq!(again.launch, None);
    assert_eq!(again.view["owner"], owner);

    let back = Started::of(&hub.take_over(hub.page(), id).await, 200);
    assert_eq!(back.launch, None);
    assert_eq!(back.view["owner"], "self");
    assert_eq!(updated(None).await, "self", "one event for each change");

    let session = hub.rig.listed(id).await;
    assert_eq!(session["owner"], "self");
    assert_eq!(session["turnRunning"], true);
    assert_eq!(hub.starts(), starts);
}

#[tokio::test(start_paused = true)]
async fn only_a_running_session_is_taken_over() {
    let hub = Hub::new().await;
    let started = hub.start(hub.page(), "").await;
    hub.end(&started).await;
    for by in [hub.page(), TOKEN_ALONE] {
        let r = hub.take_over(by, &started.id).await;
        assert_error(&r, 409, "SESSION_ENDED", "This session has ended.");
        assert_eq!(launch_of(&r), None);
        let r = hub.take_over(by, "01JF9QZZZZZZZZZZZZZZZZZZZZ").await;
        assert_error(&r, 404, "SESSION_NOT_FOUND", "Session not found.");
    }
}

#[tokio::test(start_paused = true)]
async fn an_ended_session_has_no_owner() {
    let hub = Hub::new().await;
    let started = hub.start(TOKEN_ALONE, "").await;
    let id = &started.id;
    let mut sub = subscribe(&hub.rig.sessions).await;
    hub.end(&started).await;
    let events = until_event(&mut sub, |e| {
        e["type"] == "session.updated" && e["data"]["state"] == "ended"
    })
    .await;
    let nobody = Some(&Value::Null);
    assert_eq!(events.last().unwrap()["data"].get("owner"), nobody);
    assert_eq!(hub.owner(id).await, Value::Null);
    let items = hub.rig.items(id).await;
    assert_eq!(items["session"].get("owner"), nobody);
}

#[tokio::test(start_paused = true)]
async fn only_another_hub_is_an_owner_elsewhere() {
    let hub = Hub::new().await;
    let own = hub.start(hub.page(), "").await;
    let other = hub.start(TOKEN_ALONE, "").await;
    let sessions = &hub.rig.sessions;
    assert_eq!(sessions.owner_elsewhere(&own.id).await, None);
    let owner = sessions.owner_elsewhere(&other.id).await;
    assert_eq!(owner, Some(sha256_hex(other.launch())));
    hub.end(&other).await;
    assert_eq!(sessions.owner_elsewhere(&other.id).await, None);
}

#[tokio::test(start_paused = true)]
async fn anyone_does_what_says_nothing_to_the_agent() {
    let hub = Hub::new().await;
    let own = hub.start(hub.page(), "").await;
    let other = hub.start(TOKEN_ALONE, "").await;
    for (started, by) in [(&own, TOKEN_ALONE), (&other, hub.page())] {
        let whole = format!("/api/sessions/{}", started.id);
        for (method, what, body, status) in [
            ("GET", "/items", None, 200),
            ("PUT", "/pin", Some(json!({"pinned": true})), 200),
            ("PUT", "/title", Some(json!({"title": "T"})), 200),
            ("POST", "/seen", Some(json!({})), 204),
            ("POST", "/end", Some(json!({})), 202),
            ("DELETE", "", None, 204),
        ] {
            let path = format!("{whole}{what}");
            let r = hub.app.ask(by, method, &path, body.as_ref()).await;
            assert_eq!(r.status, status, "{method} {path}: {}", r.body);
        }
        let left = hub.rig.list().await;
        assert!(left.iter().all(|session| session["id"] != started.id));
    }
}

#[tokio::test(start_paused = true)]
async fn a_session_taken_over_is_no_longer_ours() {
    let hub = Hub::new().await;
    let started = hub.start(TOKEN_ALONE, "hi").await;
    let (id, ours) = (&started.id, started.by_its_launch());
    let two = json!({"text": "two"});
    let r = hub.post(ours, id, "prompts", &two).await;
    assert_eq!(r.status, 202, "{}", r.body);
    assert_eq!(hub.take_over(hub.page(), id).await.status, 200);
    let calls = hub.rig.calls().len();
    let r = hub.post(ours, id, "prompts", &two).await;
    assert_error(&r, 409, "STARTED_ELSEWHERE", ELSEWHERE);
    assert_eq!(hub.rig.calls().len(), calls);
}
