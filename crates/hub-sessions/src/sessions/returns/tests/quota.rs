use std::sync::Arc;

use hub_agent_base::quota::{ExtraUsage, MAIN_GROUP, Quota, QuotaError, QuotaGroup, QuotaWindow};
use tokio::sync::watch;

use super::*;
use crate::quotas::Trigger;
use crate::quotas::pause::Pause;
use crate::sessions::live::tests::{ev, next};
use crate::sessions::quotas_tests::{Double, settle, start};

const ALLOWED: i64 = START + 3600;
const RESET: i64 = START + 7200;

fn used(used_bp: u64) -> Quota {
    let window = QuotaWindow {
        id: "5h".to_string(),
        label: "5h".to_string(),
        used_bp,
        resets_at: Some(RESET),
    };
    Quota {
        extra: Some(ExtraUsage {
            available: true,
            spending_until: None,
        }),
        groups: vec![QuotaGroup {
            id: MAIN_GROUP.to_string(),
            label: None,
            title: None,
            windows: vec![window],
        }],
    }
}

fn unreadable() -> Double {
    Double::new(Err(QuotaError::Stale))
}

fn until(until: i64) -> Option<Pause> {
    let spending = false;
    Some(Pause { until, spending })
}

struct Hub {
    sessions: Arc<Sessions>,
    _browsers: watch::Sender<usize>,
}

impl Hub {
    async fn started(fx: &Fixture, double: &Double) -> Hub {
        let sessions = fx.open().with_version(NOW.to_string());
        let (sessions, browsers) = start(sessions, fx, double);
        sessions.expect_returns(&fx.data).await;
        Hub {
            sessions,
            _browsers: browsers,
        }
    }

    async fn with_one_held(fx: &Fixture, double: &Double) -> Hub {
        let hub = Hub::started(fx, double).await;
        hub.sessions.bring_back();
        wait_held(fx, "01A").await;
        hub
    }

    fn paused(&self, fx: &Fixture) -> Option<Pause> {
        let (_, views) = self.sessions.quota_views();
        let view = views.into_iter().find(|view| view.agent_id == fx.ok.id);
        view?.paused
    }

    async fn all_gone(&self, fx: &Fixture) {
        wait("the rows to go", || rows(fx).is_empty()).await;
    }
}

async fn wait_held(fx: &Fixture, id: &str) {
    let is_held = || rows(fx).get(id).is_some_and(|row| row["stage"] == "held");
    wait("it to be held back", is_held).await;
}

fn one_that_was_allowed() -> Fixture {
    one_to_return(json!({"goOn": 1, "extra": ALLOWED, "unread": [{"text": "read this"}]}))
}

fn quota_note() -> Value {
    let why = SessionError::QuotaPaused.to_string();
    json!([{"kind": "quota", "name": "", "why": why}])
}

fn all_said(fx: &Fixture) -> Vec<String> {
    calls(fx).iter().filter_map(said_in).collect()
}

fn work_that_fills_the_quota() -> Value {
    let full = json!({
        "windows": [{"id": "5h", "label": "5h", "usedBp": 9600, "resetsAt": RESET}],
        "extra": {"available": true, "spendingUntil": null},
    });
    let mut work = different_work();
    let prompts = work["prompts"].as_array_mut().unwrap();
    prompts.insert(0, json!({"match": "#fill", "steps": [ev("quota", full)]}));
    work
}

async fn fill_the_quota(fx: &Fixture, sessions: &Sessions) {
    fx.create(sessions, "#fill").await;
    let is_paused = || sessions.quotas().paused(&fx.ok.id) == until(RESET);
    wait("the pause", is_paused).await;
}

#[tokio::test]
async fn the_quota_is_read_before_going_on() {
    let fx = Fixture::new();
    fx.write_script(of_new_ones(different_work()));
    let double = Double::new(Ok(used(9600)));
    let first = Hub::started(&fx, &double).await;
    let (sessions, agent) = (&first.sessions, &fx.ok.id);
    let id = idle(&fx, sessions, "hi").await;
    let other = idle(&fx, sessions, "hi").await;
    sessions.quotas().read_now(agent, Trigger::New);
    wait("the pause", || first.paused(&fx) == until(RESET)).await;
    sessions.allow_extra(agent);
    sessions.prompt(&id, "#turn", &[]).await.unwrap();
    sessions.shutdown(RESTART).await;
    assert_eq!(rows(&fx)[&id]["extra"], RESET);

    remember(&fx, of_new_ones(different_work()), &[]);
    let double = Double::held(Ok(used(1000)));
    let hub = Hub::started(&fx, &double).await;
    let sessions = &hub.sessions;
    assert_eq!(sessions.quotas().paused(agent), until(RESET));
    wait("the pause to show", || hub.paused(&fx) == until(RESET)).await;
    let before = all_said(&fx).len();
    sessions.bring_back();
    wait("the read", || double.calls().len() == 1).await;
    settle(sessions, "a tick").await;
    assert_eq!(hub.paused(&fx), until(RESET));
    assert_eq!(all_said(&fx).len(), before);
    assert!(sessions.state_of(&id).returning);

    double.release();
    hub.all_gone(&fx).await;
    assert_eq!(hub.paused(&fx), None);
    assert_eq!(all_said(&fx)[before..], ["restarted"]);
    assert!(is_back(sessions, &id) && is_back(sessions, &other));
    assert_eq!(double.calls().len(), 1);
}

#[tokio::test]
async fn held_back_by_the_quota() {
    for (double, paused) in [
        (Double::new(Ok(used(9600))), until(RESET)),
        (unreadable(), until(ALLOWED)),
    ] {
        let fx = one_that_was_allowed();
        let hub = Hub::with_one_held(&fx, &double).await;
        let sessions = &hub.sessions;
        settle(sessions, "a tick").await;
        assert_eq!(hub.paused(&fx), paused);
        let now = sessions.state_of("01A");
        assert_eq!((now.state, now.returning), (SessionState::Running, false));
        assert!(!now.turn_running);
        assert_eq!(notes(sessions, "01A"), quota_note());
        let opened = sessions.items("01A").await.unwrap();
        assert_eq!(opened.queued.len(), 1);
        assert_eq!(opened.queued[0].text, "read this");
        sessions.ask_to_stop().await;
        assert_eq!(*sessions.waiting().borrow(), []);
        let refused = sessions.prompt("01A", "go on", &[]).await;
        assert_eq!(refused, Err(SessionError::QuotaPaused));
        assert_eq!(all_said(&fx), Vec::<String>::new());

        sessions.allow_extra(&fx.ok.id);
        hub.all_gone(&fx).await;
        assert_eq!(hub.paused(&fx), None);
        assert_eq!(told(&fx, S1), ["read this", "updated"]);
    }
}

#[tokio::test]
async fn allowing_it_sends_what_was_held() {
    let fx = one_that_was_allowed();
    let hub = Hub::with_one_held(&fx, &unreadable()).await;
    let sessions = &hub.sessions;
    let mut sub = subscribe(sessions).await;
    sessions.allow_extra(&fx.ok.id);
    hub.all_gone(&fx).await;
    assert_eq!(told(&fx, S1), ["read this", "updated"]);
    assert_eq!(notes(sessions, "01A"), json!([]));
    loop {
        let event = next(&mut sub).await;
        if event["type"] == "session.updated" {
            assert_eq!(event["data"]["returnNotes"], json!([]));
            break;
        }
    }
}

#[tokio::test]
async fn a_reset_wakes_nobody() {
    for by_user in [true, false] {
        let fx = one_that_was_allowed();
        let hub = Hub::with_one_held(&fx, &unreadable()).await;
        let sessions = &hub.sessions;
        let mut sub = subscribe(sessions).await;
        fx.clock.advance(ALLOWED - START);
        settle(sessions, "a tick").await;
        assert_eq!(hub.paused(&fx), None);
        sync(sessions, "01A").await;
        assert_eq!(all_said(&fx), Vec::<String>::new());
        assert_eq!(rows(&fx)["01A"]["stage"], "held");

        let own = if by_user {
            sessions.prompt("01A", "mine", &[]).await.unwrap();
            "mine"
        } else {
            sessions.deliver("01A", letter("a mail")).await.unwrap();
            "mail: a mail"
        };
        assert_eq!(told(&fx, S1), ["read this", own]);
        assert_eq!(rows(&fx), BTreeMap::new());
        assert_eq!(notes(sessions, "01A"), json!([]));
        stops(sessions, "01A").await;
        let events = ready_now(&mut sub).await;
        assert!(events.iter().all(|e| e["type"] != "session.prompt_dropped"));
        assert!(texts(sessions, "01A").await.iter().all(|(_, sent)| *sent));
    }
}

#[tokio::test]
async fn held_ones_keep_what_was_unread() {
    let fx = one_that_was_allowed();
    let hub = Hub::with_one_held(&fx, &Double::new(Ok(used(9600)))).await;
    hub.sessions.set_model("01A", "fast").await.unwrap();
    sync(&hub.sessions, "01A").await;
    fx.clock.advance(60);
    hub.sessions.shutdown(RESTART).await;
    let kept = row(json!({
        "event": "restart", "fromVersion": NOW, "writtenAt": START + 60, "goOn": 1,
        "extra": RESET, "unread": [{"text": "read this"}], "model": "fast",
    }));
    assert_eq!(rows(&fx)["01A"], kept);

    let hub = Hub::with_one_held(&fx, &unreadable()).await;
    assert_eq!(hub.paused(&fx), until(RESET));
    assert_eq!(all_said(&fx), Vec::<String>::new());
    hub.sessions.shutdown(None).await;
    let hub = Hub::started(&fx, &unreadable()).await;
    assert_eq!(hub.sessions.state_of("01A").state, SessionState::Ended);
    assert_eq!(rows(&fx), BTreeMap::new());
    assert_eq!(all_said(&fx), Vec::<String>::new());
}

#[tokio::test]
async fn others_do_not_wait() {
    for extra in [Value::Null, json!(START)] {
        let fx = one_to_return(json!({"goOn": 1, "extra": extra}));
        let double = Double::held(Ok(used(1000)));
        let hub = Hub::started(&fx, &double).await;
        assert_eq!(hub.sessions.quotas().paused(&fx.ok.id), None);
        hub.sessions.bring_back();
        hub.all_gone(&fx).await;
        assert_eq!(told(&fx, S1), ["updated"]);
        assert_eq!(double.calls(), Vec::<String>::new());
    }
}

#[tokio::test]
async fn not_updated_waits_for_the_quota() {
    let fx = Fixture::new();
    fx.write_script(of_new_ones(work_that_fills_the_quota()));
    let hub = Hub::started(&fx, &unreadable()).await;
    let sessions = &hub.sessions;
    let id = asking(&fx, sessions, "#question").await;
    sessions.ask_to_stop().await;
    allow(sessions, &id).await;
    stops(sessions, &id).await;
    fill_the_quota(&fx, sessions).await;

    sessions.go_on().await;
    wait_held(&fx, &id).await;
    let held = json!({"fromVersion": NOW, "taken": 1, "stage": "held", "goOn": 1, "extra": RESET});
    assert_eq!(rows(&fx)[&id], row(held));
    assert_eq!(notes(sessions, &id), quota_note());
    let to_it = || -> Vec<String> {
        let of_it = agent_session(&fx, &id);
        let calls = calls(&fx).into_iter();
        let calls = calls.filter(|call| call["agentSessionId"] == of_it.as_str());
        calls.filter_map(|call| said_in(&call)).collect()
    };
    assert_eq!(to_it(), ["#question", "stop"]);

    sessions.allow_extra(&fx.ok.id);
    hub.all_gone(&fx).await;
    assert_eq!(to_it(), ["#question", "stop", "not_updated"]);
    assert_eq!(notes(sessions, &id), json!([]));
}

#[tokio::test]
async fn paused_while_it_waits_its_turn() {
    let fx = one_to_return(json!({"goOn": 1, "unread": [{"text": "read this"}]}));
    let before_it = [("01B", S2), ("01C", S3), ("01D", S4), ("01E", S5)];
    for (id, session) in before_it {
        fx.add_row(id, &fx.ok, session, "One", START);
        add_return(&fx, id, json!({"mode": "auto"}));
    }
    let script = of_new_ones(work_that_fills_the_quota());
    let script = with(script, "setMode", json!({"reply": "hang"}));
    remember(&fx, script, &[]);
    let hub = Hub::started(&fx, &unreadable()).await;
    let sessions = &hub.sessions;
    sessions
        .prompt("01A", "sent on the way", &[])
        .await
        .unwrap();
    sessions.bring_back();
    wait("the four before it", || resumed(&fx).len() == 4).await;
    fill_the_quota(&fx, sessions).await;
    assert!(!resumed(&fx).contains(&S1.to_string()));
    for (id, _) in before_it {
        sessions.end(id).await.unwrap();
    }

    wait_held(&fx, "01A").await;
    assert_eq!(told(&fx, S1), Vec::<String>::new());
    assert_eq!(notes(sessions, "01A"), quota_note());
    let unread = json!([{"text": "read this"}, {"text": "sent on the way"}]);
    assert_eq!(rows(&fx)["01A"]["unread"], unread);

    sessions.allow_extra(&fx.ok.id);
    wait("its row to go", || !rows(&fx).contains_key("01A")).await;
    assert_eq!(told(&fx, S1), ["read this", "sent on the way", "updated"]);
}
