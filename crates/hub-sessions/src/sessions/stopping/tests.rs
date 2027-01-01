use std::sync::{Arc, Mutex};
use std::time::Duration;

use hub_agent_base::session::{Folder, HubCommand, Item, split_mail};
use hub_live::still_working::StillWorking;
use serde_json::{Value, json};
use tokio::sync::watch;
use tokio::time::Instant;

use super::STOPPED_AFTER;
use crate::sessions::live::tests::{
    background, bg_item, delay, ev, exited, live, on_prompt, request, subscribe, sync, turn_done,
    until, until_kind,
};
use crate::sessions::tests::team::{
    COMPUTER, Rig, mail_of, nearly_full, new_script, plain_mail, wait_until,
};
use crate::sessions::tests::{Fixture, lead_of};
use crate::sessions::{Caller, HandedBy, SessionState};

const LONG: Duration = Duration::from_secs(60);
const PAUSE: Duration = Duration::from_secs(4);

fn wait(time: Duration) -> Value {
    delay(u64::try_from(time.as_millis()).unwrap())
}

async fn next_change(waiting: &mut watch::Receiver<Vec<StillWorking>>) -> Vec<(bool, usize)> {
    let limit = Duration::from_secs(600);
    let changed = tokio::time::timeout(limit, waiting.changed()).await;
    changed.expect("no change came").unwrap();
    let now = waiting.borrow_and_update();
    now.iter().map(|one| (one.turn, one.background)).collect()
}

#[tokio::test(start_paused = true)]
async fn a_short_pause_is_no_stop() {
    let fx = Fixture::new();
    let steps = json!([
        background(json!([bg_item("b0", 1)])),
        wait(LONG),
        turn_done(),
        wait(LONG),
        background(json!([])),
        wait(PAUSE),
        ev("turn_started", json!({})),
        wait(LONG),
        turn_done(),
        wait(PAUSE),
        ev("reply_arrived", json!({})),
    ]);
    fx.write_script(live(json!({}), on_prompt(steps)));
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    fx.create(&sessions, "go").await;
    until_kind(&mut sub, "session.turn_started").await;
    let mut waiting = sessions.waiting();
    sessions.ask_to_stop().await;

    assert_eq!(next_change(&mut waiting).await, [(true, 1)]);
    assert_eq!(next_change(&mut waiting).await, [(false, 1)]);
    let only_the_shell = Instant::now();
    assert_eq!(next_change(&mut waiting).await, [(true, 0)]);
    let again = Instant::now();
    assert!(again - only_the_shell >= LONG + PAUSE);
    assert_eq!(next_change(&mut waiting).await, []);
    assert!(again.elapsed() >= LONG + PAUSE + STOPPED_AFTER);
}

#[tokio::test]
async fn a_worker_that_waits_for_its_lead() {
    let fx = Fixture::new();
    let asks = on_prompt(json!([request("q1")]));
    fx.write_script(live(json!({"agentSessionId": null}), asks));
    let sessions = fx.open();
    let lead = fx.create(&sessions, "ask").await;
    let worker = fx.create(&sessions, "ask").await;
    sessions
        .set_lead(&worker, Some(lead_of(&lead)))
        .await
        .unwrap();
    for id in [&lead, &worker] {
        while sessions.state_of(id).state != SessionState::Waiting {
            tokio::task::yield_now().await;
        }
    }
    sessions.ask_to_stop().await;
    let waiting = sessions.waiting();
    let of = |id: &str| {
        let waiting = waiting.borrow();
        let one = waiting.iter().find(|one| one.id == id).unwrap();
        (one.needs_you, one.turn)
    };
    assert_eq!(of(&worker), (false, true));
    assert!(of(&lead).0);

    let request_id = sessions.asks_of(&worker)[0].request_id.clone();
    let to_user = sessions.hand_to_user(&worker, &request_id, HandedBy::Lead, None);
    to_user.await.unwrap();
    sync(&sessions, &worker).await;
    assert!(of(&worker).0);
    assert_eq!(waiting.borrow().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn one_the_lead_ends_is_not_waited_for() {
    let rig = Rig::new();
    rig.write_script(new_script(json!({
        "prompts": [{"steps": [request("q1")]}],
        "close": {"exit": false},
        "addPrompts": [{"read": "never"}],
    })));
    let id = rig.create("ask").await;
    rig.wait_request(&id).await;
    rig.sessions.ask_to_stop().await;
    let waiting = rig.sessions.waiting();
    assert_eq!(waiting.borrow().len(), 1);
    rig.sessions.end_for_lead(&id).await.unwrap();
    assert!(waiting.borrow().is_empty());
}

const STOP: &str = r#""event":"stop""#;
const NEVER: Duration = Duration::from_secs(3600);

fn scheduled(id: &str) -> Value {
    json!({"id": id, "kind": "scheduled", "description": "Later", "startedAt": 1,
           "stoppable": false})
}

fn shell(id: &str) -> Value {
    let mut shell = bg_item(id, 1);
    shell["stoppable"] = json!(true);
    shell
}

fn stoppable() -> Value {
    json!({
        "prompts": [
            {"match": "#busy", "steps": [request("q1")]},
            {"match": "#shell", "steps": [
                background(json!([shell("b0")])),
                request("q1"),
            ]},
            {"steps": [turn_done()]},
        ],
        "answers": [
            {"match": "allow", "steps": [turn_done()]},
            {"steps": [exited(json!("gone"))]},
        ],
        "addPrompts": [
            {"match": STOP, "read": "turn", "steps": [turn_done()]},
            {},
        ],
        "stopTask": [{"steps": [background(json!([]))]}],
    })
}

fn rig_that_waits(stopped_after: Duration) -> Rig {
    let rig = Rig::with(|sessions| sessions.with_stopped_after(stopped_after));
    rig.write_script(new_script(stoppable()));
    rig
}

fn stays(id: &str, title: &str, needs_you: bool, turn: bool, background: usize) -> Value {
    json!({"id": id, "title": title, "agent": "work",
           "needsYou": needs_you, "turn": turn, "background": background})
}

fn in_order(mut list: Vec<Value>) -> Value {
    list.sort_by_key(|one| one["id"].as_str().unwrap().to_string());
    json!(list)
}

type Changes = Arc<Mutex<Vec<Vec<Value>>>>;

impl Rig {
    async fn start_busy(&self, text: &str) -> String {
        let id = self.create(text).await;
        self.wait_request(&id).await;
        id
    }

    async fn answers(&self, id: &str, option: &str) {
        let request = self.wait_request(id).await;
        self.answer(id, &request, option).await.unwrap();
    }

    fn waited_for(&self) -> Vec<Value> {
        let waiting = self.sessions.waiting();
        let waiting = waiting.borrow();
        waiting.iter().map(|one| json!(one)).collect()
    }

    fn assert_waits_for(&self, ids: &[&str]) {
        let mut ids = ids.to_vec();
        ids.sort_unstable();
        let waited_for = self.waited_for();
        let shown: Vec<_> = waited_for.iter().map(|one| &one["id"]).collect();
        assert_eq!(shown, ids);
    }

    async fn until_it_waits_for(&self, ids: &[&str]) {
        wait_until("the sessions waited for", async || {
            self.waited_for().len() == ids.len()
        })
        .await;
        self.assert_waits_for(ids);
    }

    async fn told(&self, id: &str) -> Vec<String> {
        let session = self.items(id).await["session"]["agentSessionId"].clone();
        let mut calls = self.calls();
        calls.retain(|call| {
            call["agentSessionId"] == session
                && (call["call"] == "prompt" || call["call"] == "add_prompt")
        });
        let text = |call: &Value| {
            let text = call["text"].as_str().unwrap();
            match split_mail(text) {
                Some(mail) => match mail.hub {
                    Some(news) => json!(news)["event"].as_str().unwrap().to_string(),
                    None => mail.text,
                },
                None => text.to_string(),
            }
        };
        calls.iter().map(text).collect()
    }

    async fn wait_told(&self, id: &str, want: &[&str]) {
        wait_until("what the agent was told", async || {
            self.told(id).await.len() >= want.len()
        })
        .await;
        assert_eq!(self.told(id).await, want);
    }

    fn changes(&self) -> Changes {
        let seen = Changes::default();
        let mut waiting = self.sessions.waiting();
        let changes = seen.clone();
        tokio::spawn(async move {
            while waiting.changed().await.is_ok() {
                let list = waiting.borrow_and_update().clone();
                let list = list.iter().map(|one| json!(one)).collect();
                changes.lock().unwrap().push(list);
            }
        });
        seen
    }

    async fn has_attention(&self, id: &str) {
        wait_until("the end of its turn", async || {
            let session = self.listed(id).await;
            session["turnRunning"] == false && session["attention"] == "done"
        })
        .await;
    }
}

#[tokio::test(start_paused = true)]
async fn who_still_works() {
    let rig = rig_that_waits(NEVER);
    let shell_and_schedule = background(json!([bg_item("b0", 1), scheduled("b1")]));
    let compacts = ev("compact_started", json!({"trigger": "auto"}));
    rig.write_script(new_script(json!({
        "prompts": [
            {"match": STOP, "error": {"kind": "rejected"}},
            {"match": "a turn", "steps": [delay(1_000_000_000)]},
            {"match": "a question", "steps": [request("q1")]},
            {"match": "a compaction", "steps": [turn_done(), compacts]},
            {"match": "a shell", "steps": [shell_and_schedule, turn_done()]},
            {"steps": [turn_done()]},
        ],
        "answers": [{"steps": [turn_done()]}],
        "addPrompts": [
            {"match": STOP, "error": {"kind": "rejected"}},
            {"read": "never"},
        ],
        "commands": [{"error": {"kind": "exited"}}],
    })));
    let turn = rig.create("a turn").await;
    let question = rig.start_busy("a question").await;
    let compaction = rig.create("a compaction").await;
    let shell = rig.create("a shell").await;
    let unread = rig.start_busy("a question, then unread").await;
    let queued = rig.create("queued").await;
    rig.tell(&unread, "read this").await;
    rig.answers(&unread, "allow").await;
    rig.wait_busy(&turn).await;
    for id in [&compaction, &shell, &unread, &queued] {
        rig.has_attention(id).await;
    }
    wait_until("the compaction", async || {
        let view = rig.items(&compaction).await;
        view["items"].as_array().unwrap().last().unwrap()["type"] == "compaction"
    })
    .await;
    let compact = HubCommand::Compact { instruction: None };
    rig.sessions.command(&queued, compact).await.unwrap();
    for id in [&unread, &queued] {
        let view = rig.items(id).await;
        assert_eq!(view["turnRunning"], false);
        assert_eq!(view["queued"].as_array().unwrap().len(), 1);
    }

    rig.sessions.ask_to_stop().await;

    let want = in_order(vec![
        stays(&turn, "a turn", false, true, 0),
        stays(&question, "a question", true, true, 0),
        stays(&compaction, "a compaction", false, true, 0),
        stays(&shell, "a shell", false, false, 1),
        stays(&unread, "a question, then unread", false, true, 0),
        stays(&queued, "queued", false, true, 0),
    ]);
    wait_until("the list of who still works", async || {
        json!(rig.waited_for()) == want
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn idle_ones_are_not_waited_for() {
    let rig = rig_that_waits(NEVER);
    rig.sessions.ask_to_stop().await;
    rig.assert_waits_for(&[]);
    rig.sessions.go_on().await;
    let schedules = background(json!([scheduled("b1")]));
    rig.write_script(new_script(json!({"prompts": [
        {"match": "scheduled", "steps": [schedules, turn_done()]},
        {"steps": [turn_done()]},
    ]})));
    let scheduled = rig.create("scheduled").await;
    let idle = rig.create("idle").await;
    rig.quiet().await;
    for id in [&scheduled, &idle] {
        rig.has_attention(id).await;
    }
    let shown = rig.listed(&scheduled).await;
    assert_eq!(shown["background"][0]["kind"], "scheduled");
    rig.sessions.ask_to_stop().await;
    rig.assert_waits_for(&[]);
}

#[tokio::test(start_paused = true)]
async fn only_working_agents_are_asked() {
    let rig = rig_that_waits(NEVER);
    let own = rig.start_busy("#busy own").await;
    let another_hub = Caller::Elsewhere {
        launch: None,
        tools: None,
    };
    let (agent, work) = (&rig.fx.ok.id, rig.fx.work_str());
    let created = rig
        .sessions
        .create_as(agent, &work, "#busy elsewhere", another_hub);
    let of_another_hub = created.await.unwrap().0;
    assert_ne!(of_another_hub.owner.as_deref(), Some("self"));
    let of_another_hub = of_another_hub.id;
    rig.wait_request(&of_another_hub).await;
    let idle = rig.create("idle").await;
    rig.has_attention(&idle).await;

    rig.sessions.ask_to_stop().await;

    rig.assert_waits_for(&[&own, &of_another_hub]);
    rig.wait_told(&own, &["#busy own", "stop"]).await;
    rig.wait_told(&of_another_hub, &["#busy elsewhere", "stop"])
        .await;
    rig.tell(&idle, "later").await;
    rig.wait_told(&idle, &["idle", "later"]).await;
}

#[tokio::test(start_paused = true)]
async fn an_agent_leaves_once_it_stopped() {
    let rig = rig_that_waits(STOPPED_AFTER);
    let id = rig.start_busy("#shell").await;
    let other = rig.start_busy("#busy").await;
    let seen = rig.changes();
    let of_it = |list: &[Value]| list.iter().find(|one| one["id"] == id.as_str()).cloned();
    rig.sessions.ask_to_stop().await;
    rig.wait_told(&id, &["#shell", "stop"]).await;
    let queued = &rig.items(&id).await["queued"][0]["mail"];
    assert_eq!(queued["hub"]["event"], "stop");
    rig.assert_waits_for(&[&id, &other]);

    rig.answers(&id, "allow").await;
    let only_the_shell = stays(&id, "#shell", false, false, 1);
    wait_until("the end of the turn that read it", async || {
        of_it(&rig.waited_for()).as_ref() == Some(&only_the_shell)
    })
    .await;
    rig.answers(&other, "allow").await;
    rig.until_it_waits_for(&[&id]).await;
    assert_eq!(rig.waited_for(), [only_the_shell]);

    rig.sessions.stop_task(&id, "b0").await.unwrap();
    rig.until_it_waits_for(&[]).await;
    let first = seen.lock().unwrap().iter().find_map(|list| of_it(list));
    assert_eq!(first, Some(stays(&id, "#shell", true, true, 1)));
}

#[tokio::test(start_paused = true)]
async fn a_dropped_stop_is_not_sent_again() {
    let rig = rig_that_waits(STOPPED_AFTER);
    let mut script = stoppable();
    script["answers"] = json!([{"steps": [
        turn_done(),
        ev("prompt_dropped", json!({"promptId": "p2", "reason": null})),
    ]}]);
    script["addPrompts"] = json!([{"read": "never"}]);
    rig.write_script(new_script(script));
    let id = rig.start_busy("#busy").await;
    rig.sessions.ask_to_stop().await;
    rig.wait_told(&id, &["#busy", "stop"]).await;
    rig.answers(&id, "allow").await;
    rig.until_it_waits_for(&[]).await;
    let view = rig.items(&id).await;
    let dropped = view["items"].as_array().unwrap().last().unwrap();
    assert_eq!(dropped["mail"]["hub"]["event"], "stop");
    assert_eq!(dropped["sent"], false);
    rig.tell(&id, "later").await;
    rig.wait_told(&id, &["#busy", "stop", "later"]).await;
}

#[tokio::test(start_paused = true)]
async fn none_comes_back() {
    let rig = rig_that_waits(STOPPED_AFTER);
    let id = rig.start_busy("#busy").await;
    rig.sessions.ask_to_stop().await;
    rig.wait_told(&id, &["#busy", "stop"]).await;
    rig.answers(&id, "allow").await;
    rig.until_it_waits_for(&[]).await;
    let seen = rig.changes();

    rig.tell(&id, "#busy again").await;
    let new = rig.start_busy("#busy new").await;
    for id in [&id, &new] {
        wait_until("its question", async || {
            rig.listed(id).await["state"] == "waiting"
        })
        .await;
        rig.assert_waits_for(&[]);
    }
    rig.answers(&id, "allow").await;
    rig.wait_idle(&id).await;
    assert!(seen.lock().unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn ended_ones_leave() {
    let rig = rig_that_waits(NEVER);
    let ended = rig.start_busy("#busy ended").await;
    let deleted = rig.start_busy("#busy deleted").await;
    let exited = rig.start_busy("#busy exited").await;
    rig.sessions.ask_to_stop().await;
    rig.assert_waits_for(&[&ended, &deleted, &exited]);
    rig.sessions.end(&ended).await.unwrap();
    rig.assert_waits_for(&[&deleted, &exited]);
    rig.sessions.delete(&deleted).await.unwrap();
    rig.assert_waits_for(&[&exited]);
    rig.answers(&exited, "deny").await;
    rig.until_it_waits_for(&[]).await;
}

#[tokio::test(start_paused = true)]
async fn asking_twice_asks_once() {
    let rig = rig_that_waits(NEVER);
    let id = rig.start_busy("#busy").await;
    let all = &rig.sessions;
    tokio::join!(all.ask_to_stop(), all.ask_to_stop());
    all.ask_to_stop().await;
    rig.assert_waits_for(&[&id]);
    rig.tell(&id, "later").await;
    rig.wait_told(&id, &["#busy", "stop", "later"]).await;

    all.go_on().await;
    all.ask_to_stop().await;
    rig.assert_waits_for(&[&id]);
    let told = ["#busy", "stop", "later", "not_updated", "stop"];
    rig.wait_told(&id, &told).await;
}

#[tokio::test(start_paused = true)]
async fn a_stop_of_the_user_is_remembered() {
    let rig = rig_that_waits(NEVER);
    let written_to = rig.start_busy("#busy 1").await;
    let mailed = rig.start_busy("#busy 2").await;
    let left_alone = rig.start_busy("#busy 3").await;
    rig.sessions.ask_to_stop().await;
    for (text, id, still) in [
        ("#busy 1", &written_to, vec![mailed.as_str(), &left_alone]),
        ("#busy 2", &mailed, vec![left_alone.as_str()]),
        ("#busy 3", &left_alone, vec![]),
    ] {
        rig.wait_told(id, &[text, "stop"]).await;
        rig.stop(id).await;
        rig.assert_waits_for(&still);
    }

    rig.tell(&written_to, "go on").await;
    let mail = mail_of(&plain_mail("01MB", "go on"));
    rig.sessions.deliver(&mailed, mail).await.unwrap();
    rig.sessions.go_on().await;

    for (text, id) in [("#busy 1", &written_to), ("#busy 2", &mailed)] {
        let told = [text, "stop", "go on", "not_updated"];
        rig.wait_told(id, &told).await;
    }
    rig.tell(&left_alone, "later").await;
    rig.wait_told(&left_alone, &["#busy 3", "stop", "later"])
        .await;
}

#[tokio::test(start_paused = true)]
async fn a_hub_mail_looks_the_same_read_again() {
    let rig = rig_that_waits(NEVER);
    let id = rig.start_busy("#busy").await;
    rig.sessions.ask_to_stop().await;
    rig.wait_told(&id, &["#busy", "stop"]).await;
    rig.answers(&id, "allow").await;
    let hub_mail = async || {
        let view = rig.items(&id).await;
        let mut all = view["items"].as_array().unwrap().iter();
        all.find(|item| item["mail"]["kind"] == "hub").cloned()
    };
    wait_until("it to be read", async || hub_mail().await.is_some()).await;
    let live_one = hub_mail().await.unwrap();
    assert_eq!(live_one["mail"]["from"]["machine"], COMPUTER);
    assert_eq!(live_one["text"], "");
    let session = rig.listed(&id).await;
    assert_eq!(session["title"], "#busy");

    let given = rig.calls_named("add_prompt");
    let mut folder = Folder::new();
    folder.push_user(given[0]["text"].as_str().unwrap(), true);
    let recorded: Vec<Item> = folder.items();
    let mut script = new_script(stoppable());
    let of_agent = session["agentSessionId"].as_str().unwrap();
    script["history"][of_agent] = json!({ "items": recorded });
    rig.write_script(script);
    rig.end(&id).await;
    assert_eq!(hub_mail().await, Some(live_one));
}

#[tokio::test(start_paused = true)]
async fn one_held_back_is_not_told_to_go_on() {
    let rig = rig_that_waits(STOPPED_AFTER);
    let id = rig.start_busy("#busy").await;
    rig.sessions.ask_to_stop().await;
    rig.wait_told(&id, &["#busy", "stop"]).await;
    rig.answers(&id, "allow").await;
    rig.until_it_waits_for(&[]).await;

    rig.write_script(new_script(on_prompt(json!([nearly_full()]))));
    let filling = rig.create("fill").await;
    rig.wait_ended(&filling).await;

    rig.sessions.go_on().await;

    assert_eq!(rig.told(&id).await, ["#busy", "stop"]);
    let log = rig.fx.log_text();
    assert!(log.contains(&format!("Session {id} was not told NotUpdated")));
}

#[tokio::test(start_paused = true)]
async fn one_asked_to_stop_says_that_it_goes_on_later() {
    let rig = rig_that_waits(STOPPED_AFTER);
    let idle = rig.create("hi").await;
    rig.has_attention(&idle).await;
    let ids = [rig.start_busy("#busy").await, rig.start_busy("#busy").await];
    let [goes_on, stopped] = &ids;
    let mut sub = subscribe(&rig.sessions).await;
    let said = async |id: &str| rig.listed(id).await["goesOnLater"].clone();
    rig.sessions.ask_to_stop().await;
    for (id, later) in [(&idle, false), (goes_on, true), (stopped, true)] {
        assert_eq!(said(id).await, later);
    }
    let later = json!({"goesOnLater": true});
    until(&mut sub, "session.patch", |patch| patch["data"] == later).await;

    rig.stop(stopped).await;
    assert_eq!(said(stopped).await, false);
    rig.answers(goes_on, "allow").await;
    rig.until_it_waits_for(&[]).await;
    assert_eq!(said(goes_on).await, true);

    rig.sessions.go_on().await;
    rig.wait_told(goes_on, &["#busy", "stop", "not_updated"])
        .await;
    assert_eq!(said(goes_on).await, false);
}
