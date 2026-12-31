use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hub_agent::adapters;
use hub_agent_base::Kinds;
use hub_agent_base::quota::{ExtraUsage, MAIN_GROUP, Quota, QuotaError, QuotaGroup, QuotaWindow};
use hub_agent_base::registry::{self, NewAgent, Record};
use hub_platform::testing::write_fake_cli;
use serde_json::{Value, json};
use tokio::sync::{Semaphore, watch};

use crate::quotas::{QuotaSettings, ReadOverride, Trigger};
use crate::sessions::live::tests::{
    delay, ev, exited, live, ready_now, subscribe, turn_done, until, until_ended, until_kind,
};
use crate::sessions::tests::{Fixture, S1, S2, S3, START};
use crate::sessions::{NoticeKind, Sessions, Subscription};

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

fn open(fx: &Fixture) -> (Arc<Sessions>, watch::Sender<usize>) {
    let sessions = Arc::new(fx.open());
    let browsers = watch::Sender::new(0);
    sessions.start_quotas(settings(fx, None, &browsers));
    (sessions, browsers)
}

pub(crate) async fn eventually(what: &str, check: impl Fn() -> bool) {
    for _ in 0..2000 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("timed out waiting for {what}");
}

async fn run_turn(sessions: &Sessions, id: &str) {
    let before = sessions.quotas().turn_ends().len();
    sessions.prompt(id, "go", &[]).await.unwrap();
    eventually("the turn's end", || {
        sessions.quotas().turn_ends().len() > before
    })
    .await;
}

pub(crate) async fn settle(sessions: &Sessions, marker: &str) {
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

    let id = fx.create(&sessions, "one").await;
    until_kind(&mut sub, "session.turn_ended").await;
    eventually("the turn's end", || {
        !sessions.quotas().turn_ends().is_empty()
    })
    .await;
    settle(&sessions, "m1").await;
    assert_eq!(sessions.quotas().turn_ends(), [ok.as_str(), "m1"]);

    sessions.end(&id).await.unwrap();
    until_ended(&mut sub, &id).await;
    settle(&sessions, "m2").await;
    assert_eq!(sessions.quotas().turn_ends(), [ok.as_str(), "m1", "m2"]);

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

#[derive(Clone)]
pub(crate) struct Double {
    calls: Arc<Mutex<Vec<String>>>,
    answer: Arc<Mutex<Result<Quota, QuotaError>>>,
    gate: Option<Arc<Semaphore>>,
    dropped: Arc<AtomicBool>,
}

struct OnDrop(Arc<AtomicBool>);

impl Drop for OnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

impl Double {
    pub(crate) fn new(answer: Result<Quota, QuotaError>) -> Double {
        Double {
            calls: Arc::default(),
            answer: Arc::new(Mutex::new(answer)),
            gate: None,
            dropped: Arc::default(),
        }
    }

    pub(crate) fn held(answer: Result<Quota, QuotaError>) -> Double {
        Double {
            gate: Some(Arc::new(Semaphore::new(0))),
            ..Double::new(answer)
        }
    }

    pub(crate) fn answer(&self, answer: Result<Quota, QuotaError>) {
        *self.answer.lock().unwrap() = answer;
    }

    pub(crate) fn release(&self) {
        self.gate.as_ref().unwrap().add_permits(1);
    }

    pub(crate) fn calls(&self) -> Vec<String> {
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

pub(crate) fn start(
    sessions: Sessions,
    fx: &Fixture,
    double: &Double,
) -> (Arc<Sessions>, watch::Sender<usize>) {
    start_with(sessions, fx, double, 0)
}

pub(crate) fn window(id: &str, used_bp: u64) -> QuotaWindow {
    QuotaWindow {
        id: id.to_string(),
        label: id.to_string(),
        used_bp,
        resets_at: Some(1_796_979_600),
    }
}

fn read_quota() -> Quota {
    Quota {
        extra: None,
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
            assert!(["claude", "agy"].contains(&kind), "{line}");
            assert!(
                ["idle", "turn", "connect", "start", "new", "sign_in"].contains(&trigger),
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
        json!({"kind": "not_signed_in", "hint": "Sign in from Agent settings."})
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
    sessions.prompt(&id, "one", &[]).await.unwrap();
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
    tokio::time::timeout(Duration::from_secs(4), sessions.shutdown(None))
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
    double.release();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(quota_lines(&fx).is_empty());
}

#[tokio::test]
async fn starting_reads_when_browsers_are_there() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "a", START);
    let double = Double::new(Ok(read_quota()));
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

fn add_agy(fx: &Fixture) -> Record {
    write_fake_cli(&fx.bin, "agy", "1.0").unwrap();
    let folder = fx.home.join(".gemini").join("antigravity-cli");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("antigravity-oauth-token"), "token").unwrap();
    let new = NewAgent {
        kind: "agy",
        dir: None,
        name: "agy",
    };
    let prepared = registry::prepare(&fx.env(), new, &Kinds::new(adapters::ALL)).unwrap();
    registry::insert(&mut fx.conn(), &prepared).unwrap()
}

fn nothing_known(agent_id: &str) -> Value {
    json!({"agentId": agent_id, "quota": null, "updatedAt": null, "error": null})
}

fn turn_quota(used_bp: u64) -> Value {
    ev(
        "quota",
        json!({"windows": [
            {"id": "5h", "label": "5h", "usedBp": used_bp, "resetsAt": 1_796_979_600},
        ]}),
    )
}

fn new_quota() -> Quota {
    let mut quota = read_quota();
    quota.groups[0].windows = vec![window("5h", 300)];
    quota
}

#[tokio::test]
async fn a_new_account_is_read_at_once() {
    let fx = Fixture::new();
    fx.write_script(live(
        json!({"agentSessionId": S2}),
        json!({"prompts": [{"steps": [turn_quota(4200), turn_done()]}]}),
    ));
    let double = Double::new(Ok(read_quota()));
    let (sessions, _browsers) = start(fx.open(), &fx, &double);
    let mut sub = subscribe(&sessions).await;
    let ok = fx.ok.id.clone();
    fx.create(&sessions, "one").await;
    next_quota(&mut sub).await;
    double.answer(Err(QuotaError::Stale));
    sessions.quotas().read_now(&ok, Trigger::New);
    assert_eq!(next_quota(&mut sub).await["error"]["kind"], "stale");

    double.answer(Ok(new_quota()));
    fx.clock.advance(60);
    sessions.quotas().account_changed(&ok);
    assert_eq!(next_quota(&mut sub).await, nothing_known(&ok));
    assert_eq!(
        next_quota(&mut sub).await,
        json!({"agentId": ok, "quota": new_quota(), "updatedAt": START + 60, "error": null})
    );
    assert_eq!(double.calls().len(), 2);
    assert_eq!(
        quota_lines(&fx).last().unwrap(),
        &format!("quota {ok} claude sign_in ok")
    );

    double.answer(Err(QuotaError::Stale));
    sessions.quotas().account_changed(&ok);
    sessions.quotas().account_changed(&ok);
    assert_eq!(next_quota(&mut sub).await, nothing_known(&ok));
    until(&mut sub, "agent.quota", |e| e["data"] == nothing_known(&ok)).await;
}

#[tokio::test]
async fn a_new_account_ends_the_waiting() {
    let fx = Fixture::new();
    std::fs::write(fx.home.join(".claude-off").join(".credentials.json"), "").unwrap();
    fx.add_row("01A", &fx.ok, S1, "a", START);
    fx.add_row("01B", &fx.off, S2, "b", START);
    let (ok, other) = (fx.ok.id.clone(), fx.off.id.clone());
    let double = Double::new(Err(QuotaError::Unavailable {
        message: "rate limited".to_string(),
        retry_after: Some(3600),
    }));
    let free = Double::new(Ok(read_quota()));
    let (reader, free_reader, free_id) = (double.reader(), free.reader(), other.clone());
    let by_agent: ReadOverride = Arc::new(move |agent_id| {
        if agent_id == free_id {
            free_reader(agent_id)
        } else {
            reader(agent_id)
        }
    });
    let sessions = Arc::new(fx.open());
    let browsers = watch::Sender::new(1);
    sessions.start_quotas(QuotaSettings {
        idle: Duration::from_millis(300),
        ..settings(&fx, Some(by_agent), &browsers)
    });
    eventually("the other agent's idle reads", || free.calls().len() >= 3).await;
    assert_eq!(double.calls(), [ok.as_str()]);

    double.answer(Ok(new_quota()));
    sessions.quotas().account_changed(&ok);
    eventually("the idle read", || {
        quota_lines(&fx).contains(&format!("quota {ok} claude idle ok"))
    })
    .await;
    let of_ok = quota_lines(&fx).into_iter().filter(|l| l.contains(&ok));
    assert_eq!(
        of_ok.take(2).collect::<Vec<_>>(),
        [
            format!("quota {ok} claude start unavailable: rate limited"),
            format!("quota {ok} claude sign_in ok"),
        ]
    );

    let fx = Fixture::new();
    let agy = add_agy(&fx);
    fx.add_row("01A", &agy, S1, "a", START);
    let double = Double::new(Err(QuotaError::NotSignedIn));
    let (sessions, _browsers) = start(fx.open(), &fx, &double);
    sessions.quotas().read_now(&agy.id, Trigger::New);
    eventually("the first read", || quota_lines(&fx).len() == 1).await;
    sessions.quotas().read_now(&agy.id, Trigger::New);
    settle(&sessions, "m1").await;
    assert_eq!(double.calls().len(), 1);

    double.answer(Ok(new_quota()));
    sessions.quotas().account_changed(&agy.id);
    eventually("the read of the new account", || {
        quota_lines(&fx).len() == 2
    })
    .await;
    assert_eq!(
        quota_lines(&fx),
        [
            format!("quota {} agy new not_signed_in", agy.id),
            format!("quota {} agy sign_in ok", agy.id),
        ]
    );
}

#[tokio::test]
async fn the_old_accounts_read_is_dropped() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "a", START);
    let double = Double::held(Ok(read_quota()));
    let (sessions, _browsers) = start(fx.open(), &fx, &double);
    let mut sub = subscribe(&sessions).await;
    let ok = fx.ok.id.clone();
    sessions.quotas().read_now(&ok, Trigger::New);
    sessions.quotas().read_now(&ok, Trigger::Idle);
    eventually("the old read", || double.calls().len() == 1).await;

    sessions.quotas().account_changed(&ok);
    eventually("the old read to be dropped", || {
        double.dropped.load(Ordering::SeqCst)
    })
    .await;
    assert_eq!(next_quota(&mut sub).await, nothing_known(&ok));
    eventually("the new read", || double.calls().len() == 2).await;
    double.answer(Ok(new_quota()));
    double.release();
    assert_eq!(
        next_quota(&mut sub).await["quota"],
        serde_json::to_value(new_quota()).unwrap()
    );
    settle(&sessions, "m1").await;
    assert_eq!(double.calls().len(), 2);
    assert_eq!(quota_lines(&fx), [format!("quota {ok} claude sign_in ok")]);
    assert!(!fx.log_text().contains("ERROR"), "{}", fx.log_text());
}

#[tokio::test]
async fn an_old_process_brings_no_quota() {
    let fx = Fixture::new();
    std::fs::write(fx.home.join(".claude-off").join(".credentials.json"), "").unwrap();
    let script = |id: &str, used: u64| {
        live(
            json!({"agentSessionId": id}),
            json!({"prompts": [{"steps": [turn_quota(used), turn_done()]}]}),
        )
    };
    fx.write_script(script(S1, 4200));
    let double = Double::new(Ok(new_quota()));
    let (sessions, _browsers) = start(fx.open(), &fx, &double);
    let mut sub = subscribe(&sessions).await;
    let ok = fx.ok.id.clone();
    let id = fx.create(&sessions, "").await;
    fx.write_script(script(S2, 5200));
    let other = sessions
        .create(&fx.off.id, &fx.work_str(), "")
        .await
        .unwrap()
        .id;

    sessions.quotas().account_changed(&ok);
    until(&mut sub, "agent.quota", |e| !e["data"]["quota"].is_null()).await;
    run_turn(&sessions, &id).await;
    let used = |agent: &str| {
        let views = sessions.quotas().snapshot(|| 0).1;
        let view = views.into_iter().find(|v| v.agent_id == agent).unwrap();
        view.quota.map(|q| q.groups[0].windows[0].used_bp)
    };
    assert_eq!(used(&ok), Some(300));

    run_turn(&sessions, &other).await;
    assert_eq!(used(&fx.off.id), Some(5200));

    sessions.end(&id).await.unwrap();
    until_ended(&mut sub, &id).await;
    let mut again = script(S1, 700);
    again["history"] = json!({ S1: {"items": []} });
    fx.write_script(again);
    sessions.resume(&id, None).await.unwrap();
    run_turn(&sessions, &id).await;
    assert_eq!(used(&ok), Some(700));
}

#[tokio::test]
async fn a_stop_for_the_quota_says_until_when() {
    let fx = Fixture::new();
    let until = START + 3600;
    let filling = ev(
        "quota",
        json!({"windows": [{"id": "5h", "label": "5h", "usedBp": 9600, "resetsAt": until}],
               "extra": {"available": true, "spendingUntil": null}}),
    );
    fx.write_script(live(
        json!({"agentSessionId": null}),
        json!({"prompts": [
            {"match": "fails", "steps": [exited(json!("exit code 1: boom"))]},
            {"steps": [filling]},
        ]}),
    ));
    let (tx, mut notices) = tokio::sync::mpsc::unbounded_channel();
    let double = Double::new(Err(QuotaError::Stale));
    let (sessions, _browsers) = start(fx.open().with_notices(tx), &fx, &double);
    for (text, expected) in [("fails", None), ("fill", Some(until))] {
        let id = fx.create(&sessions, text).await;
        let notice = notices.recv().await.unwrap();
        assert_eq!((notice.session, notice.kind), (id, NoticeKind::Failed));
        assert_eq!((notice.by_user, notice.quota_until), (true, expected));
    }
}

#[tokio::test]
async fn an_agent_without_sessions_is_left_alone() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "a", START);
    let double = Double::new(Ok(read_quota()));
    let (sessions, _browsers) = start(fx.open(), &fx, &double);
    let mut sub = subscribe(&sessions).await;

    sessions.quotas().account_changed(&fx.off.id);
    settle(&sessions, "m1").await;
    assert!(ready_now(&mut sub).await.is_empty());
    assert!(double.calls().is_empty());
    let views = sessions.quotas().snapshot(|| 0).1;
    assert_eq!(views.len(), 1);
    assert_eq!(views[0].agent_id, fx.ok.id);
}

const HOUR: Duration = Duration::from_secs(3600);

async fn hours(n: u32) {
    tokio::time::sleep(HOUR * n + Duration::from_secs(30)).await;
}

fn view_of(sessions: &Sessions, agent: &str) -> Option<Value> {
    let views = sessions.quotas().snapshot(|| 0).1;
    let view = views.into_iter().find(|v| v.agent_id == agent)?;
    Some(serde_json::to_value(view).unwrap())
}

async fn tracked(sessions: &Sessions, agent: &str) {
    eventually("the agent to be tracked", || {
        view_of(sessions, agent).is_some()
    })
    .await;
}

#[cfg(feature = "test-hooks")]
#[tokio::test(start_paused = true)]
async fn idle_agents_are_read_every_interval() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "a", START);
    let double = Double::held(Ok(read_quota()));
    let sessions = Arc::new(fx.open());
    let browsers = watch::Sender::new(1);
    let starts = crate::quotas::ReadStarts::default();
    sessions.start_quotas(QuotaSettings {
        read_starts: Some(starts.clone()),
        ..settings(&fx, Some(double.reader()), &browsers)
    });
    hours(2).await;
    assert_eq!(double.calls().len(), 1);
    for _ in 0..6 {
        double.release();
    }
    hours(4).await;
    let starts = starts.lock().unwrap().clone();
    let triggers: Vec<_> = starts.iter().map(|s| s.trigger).collect();
    assert_eq!(triggers, ["start", "idle", "idle", "idle", "idle", "idle"]);
    for pair in starts[1..].windows(2) {
        let apart = pair[1].at - pair[0].at;
        assert!(apart >= HOUR, "{apart:?}");
        assert!(apart <= HOUR + Duration::from_secs(10), "{apart:?}");
    }
    let ok = &fx.ok.id;
    let lines = quota_lines(&fx);
    assert_eq!(lines[0], format!("quota {ok} claude start ok"));
    assert_eq!(lines[1..], vec![format!("quota {ok} claude idle ok"); 5]);
}

#[tokio::test(start_paused = true)]
async fn the_first_browser_reads_and_idle_reads_need_one() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "a", START);
    let double = Double::new(Ok(read_quota()));
    let (_sessions, browsers) = start(fx.open(), &fx, &double);
    let connected = |times| vec![format!("quota {} claude connect ok", fx.ok.id); times];
    hours(3).await;
    assert_eq!(quota_lines(&fx), connected(0));
    for (now, reads) in [(1, 1), (2, 1), (1, 1), (0, 1)] {
        browsers.send_replace(now);
        tokio::time::sleep(Duration::from_secs(30)).await;
        assert_eq!(quota_lines(&fx), connected(reads), "{now}");
    }
    hours(3).await;
    assert_eq!(quota_lines(&fx), connected(1));
    browsers.send_replace(1);
    tokio::time::sleep(Duration::from_secs(30)).await;
    assert_eq!(quota_lines(&fx), connected(2));
}

#[tokio::test(start_paused = true)]
async fn retry_after_pauses_idle_reads() {
    let fx = Fixture::new();
    fx.add_row("01A", &fx.ok, S1, "a", START);
    let double = Double::new(Err(QuotaError::Unavailable {
        message: "rate limited".to_string(),
        retry_after: Some(3 * 3600),
    }));
    let (_sessions, _browsers) = start_with(fx.open(), &fx, &double, 1);
    let ok = &fx.ok.id;
    let refused = format!("quota {ok} claude start unavailable: rate limited");
    tokio::time::sleep(3 * HOUR - Duration::from_secs(30)).await;
    assert_eq!(quota_lines(&fx), [refused.as_str()]);
    double.answer(Ok(read_quota()));
    tokio::time::sleep(Duration::from_secs(60)).await;
    let read = format!("quota {ok} claude idle ok");
    assert_eq!(quota_lines(&fx), [refused, read]);
}

#[tokio::test(start_paused = true)]
async fn running_turns_pause_idle_reads() {
    let fx = Fixture::new();
    fx.write_script(live(
        json!({}),
        json!({"prompts": [{"steps": [delay(3 * 3_600_000), turn_done()]}]}),
    ));
    let double = Double::new(Ok(read_quota()));
    let (sessions, _browsers) = start_with(fx.open(), &fx, &double, 1);
    let id = fx.create(&sessions, "").await;
    tracked(&sessions, &fx.ok.id).await;
    sessions.prompt(&id, "slow", &[]).await.unwrap();
    hours(2).await;
    assert!(sessions.turn_running(&fx.ok.id));
    let new = format!("quota {} claude new ok", fx.ok.id);
    assert_eq!(quota_lines(&fx), [new.as_str()]);

    tokio::time::sleep(HOUR).await;
    let idle = format!("quota {} claude idle ok", fx.ok.id);
    assert_eq!(quota_lines(&fx), [new, idle]);
}

#[tokio::test(start_paused = true)]
async fn a_working_agent_that_may_spend_extra_usage_is_read_without_a_browser() {
    for available in [true, false] {
        let fx = Fixture::new();
        let mut told = turn_quota(1500);
        told["data"]["extra"] = json!({"available": available, "spendingUntil": null});
        fx.write_script(live(
            json!({}),
            json!({"prompts": [{"match": "work", "steps": [told]}]}),
        ));
        let mut read = new_quota();
        read.extra = Some(ExtraUsage {
            available,
            spending_until: None,
        });
        let double = Double::new(Ok(read));
        let (sessions, _browsers) = start(fx.open(), &fx, &double);
        let id = fx.create(&sessions, "").await;
        tracked(&sessions, &fx.ok.id).await;
        sessions.prompt(&id, "work", &[]).await.unwrap();
        tokio::time::sleep(Duration::from_secs(100)).await;
        assert_eq!(double.calls().len(), 0, "{available}");
        tokio::time::sleep(Duration::from_secs(40)).await;
        assert_eq!(double.calls().len(), usize::from(available));
        hours(1).await;
        let reads = double.calls().len();
        assert_eq!(reads > 20, available, "{reads}");
    }
}

#[tokio::test]
async fn only_agents_that_ask_for_it_are_read_after_a_turn() {
    let fx = Fixture::new();
    let agy = add_agy(&fx).id;
    let claude = fx.ok.id.clone();
    fx.add_row("01A", &fx.ok, S1, "a", START);
    let record = registry::record(&fx.conn(), &agy).unwrap();
    fx.add_row("01B", &record, S2, "b", START);
    let double = Double::new(Ok(read_quota()));
    let (sessions, _browsers) = start(fx.open(), &fx, &double);
    sessions.quotas().turn_ended(&claude);
    sessions.quotas().turn_ended(&agy);
    eventually("the read", || quota_lines(&fx).len() == 1).await;
    settle(&sessions, "m1").await;
    assert_eq!(quota_lines(&fx), [format!("quota {agy} agy turn ok")]);
    assert_eq!(double.calls(), [agy.as_str()]);
    let read = serde_json::to_value(read_quota()).unwrap();
    assert_eq!(view_of(&sessions, &agy).unwrap()["quota"], read);
    assert_eq!(view_of(&sessions, &claude), Some(nothing_known(&claude)));
}

#[tokio::test]
async fn a_signed_out_agent_is_read_again_once_its_sign_in_changes() {
    let fx = Fixture::new();
    let agy = add_agy(&fx);
    fx.add_row("01A", &agy, S1, "a", START);
    let double = Double::new(Err(QuotaError::NotSignedIn));
    let (sessions, _browsers) = start(fx.open(), &fx, &double);
    let refused = |times| vec![format!("quota {} agy turn not_signed_in", agy.id); times];
    sessions.quotas().turn_ended(&agy.id);
    eventually("the first read", || quota_lines(&fx).len() == 1).await;
    assert_eq!(
        view_of(&sessions, &agy.id).unwrap()["error"],
        json!({"kind": "not_signed_in", "hint": "Sign in from Agent settings."})
    );
    sessions.quotas().turn_ended(&agy.id);
    sessions.quotas().turn_ended(&agy.id);
    settle(&sessions, "m1").await;
    assert_eq!(double.calls().len(), 1);

    let folder = fx.home.join(".gemini").join("antigravity-cli");
    std::fs::File::options()
        .write(true)
        .open(folder.join("antigravity-oauth-token"))
        .unwrap()
        .set_modified(std::time::SystemTime::now() + Duration::from_secs(10))
        .unwrap();
    sessions.quotas().turn_ended(&agy.id);
    eventually("the second read", || quota_lines(&fx).len() == 2).await;
    assert_eq!(quota_lines(&fx), refused(2));
}

fn remove_cli(fx: &Fixture, name: &str) {
    for file in std::fs::read_dir(&fx.bin).unwrap() {
        let path = file.unwrap().path();
        if path.file_stem().is_some_and(|stem| stem == name) {
            std::fs::remove_file(path).unwrap();
        }
    }
}

#[tokio::test]
async fn status_comes_first() {
    let fx = Fixture::new();
    let agy = add_agy(&fx);
    fx.add_row("01A", &fx.off, S1, "a", START);
    fx.add_row("01B", &agy, S2, "b", START);
    let double = Double::new(Ok(read_quota()));
    let (sessions, _browsers) = start(fx.open(), &fx, &double);
    let read = serde_json::to_value(read_quota()).unwrap();
    let look = async |agent: &str| {
        let before = quota_lines(&fx).len();
        sessions.quotas().read_now(agent, Trigger::Connect);
        eventually("the look", || quota_lines(&fx).len() > before).await;
        let line = quota_lines(&fx).pop().unwrap();
        (line, view_of(&sessions, agent).unwrap())
    };
    let off = fx.off.id.as_str();
    let folder = fx.home.join(".claude-off");

    let (line, view) = look(off).await;
    assert_eq!(line, format!("quota {off} claude connect not_signed_in"));
    let hint = "Sign in from Agent settings.";
    let error = json!({"kind": "not_signed_in", "hint": hint});
    assert_eq!((&view["error"], &view["quota"]), (&error, &Value::Null));

    std::fs::write(folder.join(".credentials.json"), "").unwrap();
    let moved = fx.home.join(".claude-moved");
    std::fs::rename(&folder, &moved).unwrap();
    let message = format!(
        "{} no longer exists. Restore it, or remove this agent.",
        folder.display()
    );
    let (line, view) = look(off).await;
    let unavailable = format!("claude connect unavailable: {message}");
    assert_eq!(line, format!("quota {off} {unavailable}"));
    let error = json!({"kind": "unavailable", "message": message});
    assert_eq!((&view["error"], &view["quota"]), (&error, &Value::Null));
    assert!(double.calls().is_empty());

    std::fs::rename(&moved, &folder).unwrap();
    remove_cli(&fx, "claude");
    let (line, view) = look(off).await;
    assert_eq!(line, format!("quota {off} claude connect ok"));
    assert_eq!((&view["error"], &view["quota"]), (&Value::Null, &read));

    let agy = agy.id.as_str();
    assert_eq!(look(agy).await.0, format!("quota {agy} agy connect ok"));
    remove_cli(&fx, "agy");
    let message = "agy not found on PATH. Install it, then refresh.";
    let (line, view) = look(agy).await;
    let unavailable = format!("agy connect unavailable: {message}");
    assert_eq!(line, format!("quota {agy} {unavailable}"));
    let error = json!({"kind": "unavailable", "message": message});
    assert_eq!((&view["error"], &view["quota"]), (&error, &read));
    assert_eq!(double.calls(), [off, agy]);
}

fn telling_script(agent_session_id: &str) -> Value {
    let mut script = live(
        json!({"agentSessionId": agent_session_id}),
        json!({"prompts": [
            {"match": "go", "steps": [turn_quota(2400), turn_done()]},
            {"steps": [turn_done()]},
        ]}),
    );
    script["existing"] = json!([{"agentSessionId": S3, "title": "Old", "updatedAt": null}]);
    script
}

fn sign_in_off(fx: &Fixture) {
    let folder = fx.home.join(".claude-off");
    std::fs::write(folder.join(".credentials.json"), "").unwrap();
}

#[tokio::test]
async fn every_agent_with_sessions_is_listed() {
    let fx = Fixture::new();
    sign_in_off(&fx);
    fx.write_script(telling_script(S1));
    let (sessions, _browsers) = open(&fx);
    let listed = || serde_json::to_value(sessions.quotas().snapshot(|| 0).1).unwrap();
    let (ok, off) = (fx.ok.id.as_str(), fx.off.id.as_str());
    fx.create(&sessions, "plain").await;
    tracked(&sessions, ok).await;
    assert_eq!(listed(), json!([nothing_known(ok)]));

    fx.write_script(telling_script(S2));
    let work = fx.work_str();
    sessions.create(off, &work, "plain").await.unwrap();
    tracked(&sessions, off).await;
    let mut ids = [ok, off];
    ids.sort();
    assert_eq!(listed(), json!(ids.map(nothing_known)));
}

#[tokio::test]
async fn a_turn_tells_of_its_agent_only() {
    let fx = Fixture::new();
    sign_in_off(&fx);
    fx.write_script(telling_script(S1));
    let (sessions, _browsers) = open(&fx);
    let mut sub = subscribe(&sessions).await;
    let (ok, off) = (fx.ok.id.as_str(), fx.off.id.as_str());
    let work = fx.work_str();
    sessions.create(off, &work, "plain").await.unwrap();
    tracked(&sessions, off).await;
    fx.write_script(telling_script(S2));
    let id = fx.create(&sessions, "").await;
    tracked(&sessions, ok).await;
    ready_now(&mut sub).await;
    run_turn(&sessions, &id).await;
    let events = ready_now(&mut sub).await;
    let told: Vec<_> = events
        .iter()
        .filter(|e| e["type"] == "agent.quota")
        .map(|e| e["data"]["agentId"].as_str().unwrap())
        .collect();
    assert_eq!(told, [ok]);
    assert_eq!(view_of(&sessions, off), Some(nothing_known(off)));
    let known = view_of(&sessions, ok).unwrap();
    assert_eq!(known["quota"]["groups"][0]["windows"][0]["usedBp"], 2400);
}

#[tokio::test]
async fn agents_follow_the_session_list() {
    let fx = Fixture::new();
    sign_in_off(&fx);
    fx.write_script(telling_script(S1));
    let (sessions, _browsers) = open(&fx);
    let (ok, off) = (fx.ok.id.as_str(), fx.off.id.as_str());
    let gone = async |agent: &str| {
        eventually("the agent to go", || view_of(&sessions, agent).is_none()).await;
    };
    let used = |agent: &str| {
        let quota = view_of(&sessions, agent).unwrap()["quota"].take();
        quota["groups"][0]["windows"][0]["usedBp"].clone()
    };
    let first = fx.create(&sessions, "").await;
    tracked(&sessions, ok).await;
    run_turn(&sessions, &first).await;
    assert_eq!(used(ok), 2400);
    sessions.delete(&first).await.unwrap();
    gone(ok).await;

    fx.write_script(telling_script(S2));
    let second = fx.create(&sessions, "plain").await;
    tracked(&sessions, ok).await;
    assert_eq!(view_of(&sessions, ok), Some(nothing_known(ok)));

    let work = fx.work_str();
    sessions.import(off, S3, &work, None).await.unwrap();
    tracked(&sessions, off).await;
    assert_eq!(view_of(&sessions, off), Some(nothing_known(off)));
    sessions.remove_agent(off).await.unwrap();
    gone(off).await;

    run_turn(&sessions, &second).await;
    assert_eq!(used(ok), 2400);
}
