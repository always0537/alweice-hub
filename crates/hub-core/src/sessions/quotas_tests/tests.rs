//! The quota service with real sessions (DESIGN-17 I5) and its reads: what the actors and the
//! session list tell it, and reading an agent's quota once. Nothing here reads a real quota:
//! every read goes through a [`Double`].

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hub_agent::quota::{MAIN_GROUP, Quota, QuotaError, QuotaGroup, QuotaWindow};
use serde_json::{Value, json};
use tokio::sync::{Semaphore, watch};

use crate::quotas::{QuotaSettings, ReadOverride, Trigger};
use crate::sessions::live::tests::{
    delay, ev, exited, live, subscribe, turn_done, until, until_ended, until_kind,
};
use crate::sessions::tests::{Fixture, S1, S2, S3, START};
use crate::sessions::{Sessions, Subscription};

/// The service's settings in these tests: idle reads an hour apart, and the number of
/// browsers from `browsers` (the service ends once its sender is dropped, so a test keeps it).
fn settings(
    fx: &Fixture,
    reader_override: Option<ReadOverride>,
    browsers: &watch::Sender<usize>,
) -> QuotaSettings {
    QuotaSettings {
        probe_dir: fx.data.join("quota-probe"),
        reader_override,
        idle: Duration::from_secs(3600),
        browsers: browsers.subscribe(),
        #[cfg(feature = "test-hooks")]
        read_starts: None,
    }
}

/// `Sessions` on the fixture with the quota service started and no browser (so nothing is
/// read on its own); the sender of the number of browsers.
fn open(fx: &Fixture) -> (Arc<Sessions>, watch::Sender<usize>) {
    let sessions = Arc::new(fx.open());
    let browsers = watch::Sender::new(0);
    sessions.start_quotas(settings(fx, None, &browsers));
    (sessions, browsers)
}

/// Waits (real time, up to 20 seconds) until `check` holds.
async fn eventually(what: &str, check: impl Fn() -> bool) {
    for _ in 0..2000 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("timed out waiting for {what}");
}

/// Waits until the service took every message sent before this call: it takes them in order,
/// so once a marker sent now is seen, the ones before it were taken.
async fn settle(sessions: &Sessions, marker: &str) {
    sessions.quotas().turn_ended(marker);
    eventually(marker, || {
        sessions.quotas().turn_ends().last().map(String::as_str) == Some(marker)
    })
    .await;
}

#[tokio::test]
async fn turn_ends_reach_the_service() {
    let fx = Fixture::new();
    fx.write_script(live(
        json!({}),
        json!({"prompts": [
            {"match": "one", "steps": [turn_done()]},
            {"match": "cut", "steps": [delay(200), exited(json!("exit code 1: boom"))]},
        ]}),
    ));
    let (sessions, _browsers) = open(&fx);
    let mut sub = subscribe(&sessions).await;
    let ok = fx.ok.id.clone();

    // A turn ends (the actor tells the service after `session.turn_ended` went out).
    let id = fx.create(&sessions, "one").await;
    until_kind(&mut sub, "session.turn_ended").await;
    eventually("the turn's end", || {
        !sessions.quotas().turn_ends().is_empty()
    })
    .await;
    settle(&sessions, "m1").await;
    assert_eq!(sessions.quotas().turn_ends(), [ok.as_str(), "m1"]);

    // The CLI ends while no turn runs: nothing. The actor would have told the service before
    // the `session.updated` that says the session ended.
    sessions.end(&id).await.unwrap();
    until_ended(&mut sub, &id).await;
    settle(&sessions, "m2").await;
    assert_eq!(sessions.quotas().turn_ends(), [ok.as_str(), "m1", "m2"]);

    // The CLI ends during a turn: that turn ended too (told before `session.updated`).
    fx.write_script(live(
        json!({"agentSessionId": S3}),
        json!({"prompts": [
            {"match": "cut", "steps": [delay(200), exited(json!("exit code 1: boom"))]},
        ]}),
    ));
    let other = fx.create(&sessions, "cut").await;
    until(&mut sub, "session.state", |e| {
        e["data"]["turnRunning"] == true
    })
    .await;
    let events = until_ended(&mut sub, &other).await;
    assert!(
        !events.iter().any(|e| e["type"] == "session.turn_ended"),
        "{events:?}"
    );
    settle(&sessions, "m3").await;
    assert_eq!(
        sessions.quotas().turn_ends(),
        [ok.as_str(), "m1", "m2", ok.as_str(), "m3"]
    );
}

#[tokio::test]
async fn turn_running_is_read_from_live_sessions() {
    let fx = Fixture::new();
    fx.write_script(live(
        json!({"agentSessionId": S2}),
        json!({"prompts": [{"steps": [delay(300), turn_done()]}]}),
    ));
    let (sessions, _browsers) = open(&fx);
    let mut sub = subscribe(&sessions).await;
    assert!(!sessions.turn_running(&fx.ok.id));
    fx.create(&sessions, "go").await;
    until(&mut sub, "session.state", |e| {
        e["data"]["turnRunning"] == true
    })
    .await;
    assert!(sessions.turn_running(&fx.ok.id));
    assert!(!sessions.turn_running(&fx.off.id));
    assert!(!sessions.turn_running("no-such-agent"));
    let events: Vec<Value> = until(&mut sub, "session.state", |e| {
        e["data"]["turnRunning"] == false
    })
    .await;
    assert!(events.iter().any(|e| e["type"] == "session.turn_ended"));
    assert!(!sessions.turn_running(&fx.ok.id));
}

/// Reads in place of the agent's reader: notes the agent of each call and answers what the
/// test set; when `held`, each call waits for [`Double::release`] first.
#[derive(Clone)]
struct Double {
    calls: Arc<Mutex<Vec<String>>>,
    answer: Arc<Mutex<Result<Quota, QuotaError>>>,
    gate: Option<Arc<Semaphore>>,
    /// Set when a call's future is dropped.
    dropped: Arc<AtomicBool>,
}

/// Sets its flag when dropped.
struct OnDrop(Arc<AtomicBool>);

impl Drop for OnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

impl Double {
    fn new(answer: Result<Quota, QuotaError>) -> Double {
        Double {
            calls: Arc::default(),
            answer: Arc::new(Mutex::new(answer)),
            gate: None,
            dropped: Arc::default(),
        }
    }

    fn held(answer: Result<Quota, QuotaError>) -> Double {
        Double {
            gate: Some(Arc::new(Semaphore::new(0))),
            ..Double::new(answer)
        }
    }

    fn answer(&self, answer: Result<Quota, QuotaError>) {
        *self.answer.lock().unwrap() = answer;
    }

    /// Lets one waiting (or the next) call answer.
    fn release(&self) {
        self.gate.as_ref().unwrap().add_permits(1);
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }

    fn reader(&self) -> ReadOverride {
        let this = self.clone();
        Arc::new(move |agent_id| {
            let this = this.clone();
            Box::pin(async move {
                let _dropped = OnDrop(this.dropped.clone());
                this.calls.lock().unwrap().push(agent_id);
                if let Some(gate) = &this.gate {
                    gate.acquire().await.unwrap().forget();
                }
                this.answer.lock().unwrap().clone()
            })
        })
    }
}

/// `sessions` with the service started, reading through `double`, with `browsers` browsers;
/// the sender of their number.
fn start_with(
    sessions: Sessions,
    fx: &Fixture,
    double: &Double,
    browsers: usize,
) -> (Arc<Sessions>, watch::Sender<usize>) {
    let sessions = Arc::new(sessions);
    let count = watch::Sender::new(browsers);
    sessions.start_quotas(settings(fx, Some(double.reader()), &count));
    (sessions, count)
}

/// `sessions` with the service started, reading through `double`, and no browser.
fn start(
    sessions: Sessions,
    fx: &Fixture,
    double: &Double,
) -> (Arc<Sessions>, watch::Sender<usize>) {
    start_with(sessions, fx, double, 0)
}

fn window(id: &str, used_bp: u64) -> QuotaWindow {
    QuotaWindow {
        id: id.to_string(),
        label: id.to_string(),
        used_bp,
        resets_at: Some(1_796_979_600),
    }
}

/// `main: [5h=1000, 7d=2000, model:Fable=0]`.
fn read_quota() -> Quota {
    Quota {
        groups: vec![QuotaGroup {
            id: MAIN_GROUP.to_string(),
            label: None,
            title: None,
            windows: vec![
                window("5h", 1000),
                window("7d", 2000),
                window("model:Fable", 0),
            ],
        }],
    }
}

/// The `quota ...` lines of the core's log, each checked against
/// `^\S+ INFO quota <agentId> claude (idle|turn|connect|start|new)
/// (ok|not_signed_in|stale|unavailable(: .+)?)$`, as `quota ...` (without the time and level).
fn quota_lines(fx: &Fixture) -> Vec<String> {
    let log = std::fs::read_to_string(fx.data.join("logs").join("core.log")).unwrap_or_default();
    log.lines()
        .filter(|l| l.contains(" INFO quota "))
        .map(|line| {
            let (time, rest) = line.split_once(' ').unwrap();
            assert!(
                !time.is_empty() && !time.contains(char::is_whitespace),
                "{line}"
            );
            let rest = rest.strip_prefix("INFO quota ").expect(line);
            let mut parts = rest.splitn(4, ' ');
            let (agent, kind, trigger, result) = (
                parts.next().unwrap(),
                parts.next().unwrap(),
                parts.next().unwrap(),
                parts.next().expect(line),
            );
            assert!(
                !agent.is_empty() && agent.chars().all(|c| c.is_ascii_alphanumeric()),
                "{line}"
            );
            assert_eq!(kind, "claude", "{line}");
            assert!(
                ["idle", "turn", "connect", "start", "new"].contains(&trigger),
                "{line}"
            );
            let ok = ["ok", "not_signed_in", "stale", "unavailable"].contains(&result)
                || result
                    .strip_prefix("unavailable: ")
                    .is_some_and(|m| !m.is_empty());
            assert!(ok, "{line}");
            format!("quota {rest}")
        })
        .collect()
}

/// The data of the next `agent.quota`.
async fn next_quota(sub: &mut Subscription) -> Value {
    until_kind(sub, "agent.quota").await.pop().unwrap()["data"].clone()
}

#[tokio::test]
async fn a_read_updates_the_agent() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "a", START);
    let double = Double::new(Ok(read_quota()));
    let (sessions, _browsers) = start(fx.open(), &fx, &double);
    let mut sub = subscribe(&sessions).await;
    let ok = fx.ok.id.clone();

    sessions.quotas().read_now(&ok, Trigger::New);
    let sent = next_quota(&mut sub).await;
    let view = json!({"agentId": ok, "quota": read_quota(), "updatedAt": START, "error": null});
    assert_eq!(sent, view);
    let (_, views) = sessions.quotas().snapshot(|| 0);
    assert_eq!(serde_json::to_value(&views).unwrap(), json!([view]));
    assert_eq!(double.calls(), [ok.as_str()]);
    assert_eq!(quota_lines(&fx), [format!("quota {ok} claude new ok")]);
}

#[tokio::test]
async fn failures_keep_the_last_quota() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "a", START);
    let double = Double::new(Ok(read_quota()));
    let (sessions, _browsers) = start(fx.open(), &fx, &double);
    let mut sub = subscribe(&sessions).await;
    let ok = fx.ok.id.clone();
    let q = serde_json::to_value(read_quota()).unwrap();

    sessions.quotas().read_now(&ok, Trigger::New);
    assert_eq!(next_quota(&mut sub).await["updatedAt"], START);

    double.answer(Err(QuotaError::Unavailable {
        message: "rate limited".to_string(),
        retry_after: Some(60),
    }));
    fx.clock.advance(60);
    sessions.quotas().read_now(&ok, Trigger::Turn);
    let sent = next_quota(&mut sub).await;
    assert_eq!(
        sent,
        json!({"agentId": ok, "quota": q, "updatedAt": START,
               "error": {"kind": "unavailable", "message": "rate limited"}})
    );

    double.answer(Err(QuotaError::Stale));
    sessions.quotas().read_now(&ok, Trigger::Idle);
    let sent = next_quota(&mut sub).await;
    assert_eq!(sent["error"], json!({"kind": "stale"}));
    assert_eq!(sent["quota"], q);
    assert_eq!(sent["updatedAt"], START);

    double.answer(Err(QuotaError::NotSignedIn));
    sessions.quotas().read_now(&ok, Trigger::Connect);
    let sent = next_quota(&mut sub).await;
    assert_eq!(
        sent["error"],
        json!({"kind": "not_signed_in", "hint": "Run claude in a terminal to sign in"})
    );
    assert_eq!(sent["quota"], q);

    double.answer(Ok(read_quota()));
    sessions.quotas().read_now(&ok, Trigger::Start);
    let sent = next_quota(&mut sub).await;
    assert_eq!(
        sent,
        json!({"agentId": ok, "quota": q, "updatedAt": START + 60, "error": null})
    );

    assert_eq!(
        quota_lines(&fx),
        [
            format!("quota {ok} claude new ok"),
            format!("quota {ok} claude turn unavailable: rate limited"),
            format!("quota {ok} claude idle stale"),
            format!("quota {ok} claude connect not_signed_in"),
            format!("quota {ok} claude start ok"),
        ]
    );
}

#[tokio::test]
async fn one_read_at_a_time() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "a", START);
    let double = Double::held(Ok(read_quota()));
    let (sessions, _browsers) = start(fx.open(), &fx, &double);
    let mut sub = subscribe(&sessions).await;
    let ok = fx.ok.id.clone();

    sessions.quotas().read_now(&ok, Trigger::New);
    sessions.quotas().read_now(&ok, Trigger::Idle);
    sessions.quotas().read_now(&ok, Trigger::Connect);
    eventually("the first read", || double.calls().len() == 1).await;
    // The other two have been taken once a marker sent after them is.
    settle(&sessions, "m1").await;
    assert_eq!(double.calls().len(), 1);

    double.release();
    next_quota(&mut sub).await;
    eventually("the read again", || double.calls().len() == 2).await;
    double.release();
    eventually("the second log line", || quota_lines(&fx).len() == 2).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(double.calls(), [ok.as_str(), ok.as_str()]);
    assert_eq!(
        quota_lines(&fx),
        [
            format!("quota {ok} claude new ok"),
            format!("quota {ok} claude connect ok"),
        ]
    );
}

#[tokio::test]
async fn reads_do_not_override_newer_turn_windows() {
    let fx = Fixture::new();
    let turn = ev(
        "quota",
        json!({"windows": [{"id": "5h", "label": "5h", "usedBp": 4200, "resetsAt": 1_796_979_600}]}),
    );
    fx.write_script(live(
        json!({"agentSessionId": S2}),
        json!({"prompts": [{"match": "one", "steps": [turn, turn_done()]}]}),
    ));
    let double = Double::held(Ok(read_quota()));
    let (sessions, _browsers) = start(fx.open(), &fx, &double);
    let mut sub = subscribe(&sessions).await;
    let ok = fx.ok.id.clone();
    let id = fx.create(&sessions, "").await;
    eventually("the agent to be tracked", || {
        !sessions.quotas().snapshot(|| 0).1.is_empty()
    })
    .await;

    sessions.quotas().read_now(&ok, Trigger::Turn);
    eventually("the read to start", || double.calls().len() == 1).await;
    sessions.prompt(&id, "one").await.unwrap();
    let sent = next_quota(&mut sub).await;
    assert_eq!(sent["quota"]["groups"][0]["windows"][0]["usedBp"], 4200);
    double.release();
    let sent = next_quota(&mut sub).await;
    let mut expected = read_quota();
    expected.groups[0].windows[0] = window("5h", 4200);
    assert_eq!(sent["quota"], serde_json::to_value(&expected).unwrap());
    assert_eq!(sent["error"], Value::Null);
}

#[tokio::test]
async fn reads_without_home_or_entry() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "a", START);
    let double = Double::new(Ok(read_quota()));
    let (sessions, _browsers) = start(fx.open_with(None, fx.driver.clone()), &fx, &double);
    let mut sub = subscribe(&sessions).await;
    let ok = fx.ok.id.clone();

    // `off` has no session: not tracked, so nothing at all. The service takes the messages in
    // order, so the read of `ok` after it shows it was taken.
    sessions.quotas().read_now(&fx.off.id, Trigger::New);
    sessions.quotas().read_now(&ok, Trigger::New);
    let sent = next_quota(&mut sub).await;
    assert_eq!(
        sent,
        json!({"agentId": ok, "quota": null, "updatedAt": null,
               "error": {"kind": "unavailable", "message": hub_platform::NO_HOME_MESSAGE}})
    );
    assert!(double.calls().is_empty());
    assert_eq!(
        quota_lines(&fx),
        [format!(
            "quota {ok} claude new unavailable: {}",
            hub_platform::NO_HOME_MESSAGE
        )]
    );
}

#[tokio::test]
async fn shutdown_drops_reads() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "a", START);
    let double = Double::held(Ok(read_quota()));
    let (sessions, _browsers) = start(fx.open(), &fx, &double);

    sessions.quotas().read_now(&fx.ok.id, Trigger::New);
    eventually("the read to start", || double.calls().len() == 1).await;
    tokio::time::timeout(Duration::from_secs(4), sessions.shutdown())
        .await
        .expect("shutdown took longer than 4 seconds");
    let dropped = double.dropped.clone();
    tokio::time::timeout(Duration::from_secs(4), async {
        while !dropped.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the read was not dropped");
    // Even let go, a dropped read writes nothing.
    double.release();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(quota_lines(&fx).is_empty());
}

#[tokio::test]
async fn starting_reads_when_browsers_are_there() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "a", START);
    let double = Double::new(Ok(read_quota()));
    // A browser is connected before the service starts.
    let (_sessions, _browsers) = start_with(fx.open(), &fx, &double, 1);
    eventually("the read at the start", || quota_lines(&fx).len() == 1).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        quota_lines(&fx),
        [format!("quota {} claude start ok", fx.ok.id)]
    );
    assert_eq!(double.calls(), [fx.ok.id.as_str()]);
}

#[tokio::test]
async fn reply_arrived_is_not_a_turn_end() {
    let fx = Fixture::new();
    fx.write_script(live(
        json!({}),
        json!({"prompts": [
            {"steps": [turn_done(), ev("reply_arrived", json!({}))]},
        ]}),
    ));
    let (sessions, _browsers) = open(&fx);
    let mut sub = subscribe(&sessions).await;
    let ok = fx.ok.id.clone();

    let id = fx.create(&sessions, "one").await;
    until_kind(&mut sub, "session.turn_ended").await;
    // The reply's mark is the second `done` after the turn's end (each sends a patch).
    for _ in 0..2 {
        until(&mut sub, "session.patch", |e| {
            e["session"] == id.as_str() && e["data"]["attention"] == "done"
        })
        .await;
    }
    until(&mut sub, "session.updated", |e| e["session"] == id.as_str()).await;
    settle(&sessions, "m1").await;
    assert_eq!(sessions.quotas().turn_ends(), [ok.as_str(), "m1"]);
}
