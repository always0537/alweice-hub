use serde_json::{Value, json};

use super::*;
use crate::machines::MachineState;
use crate::push::NoticeKind;

fn machine(id: &str, name: &str) -> MachineView {
    MachineView {
        id: id.to_string(),
        name: name.to_string(),
        target: "me@dev-box".to_string(),
        os: "linux".to_string(),
        state: MachineState::Connected,
        reason: None,
        actions: Vec::new(),
        warnings: Vec::new(),
        compatible: true,
        remote_version: None,
        remote_api: None,
        features: Vec::new(),
        held_build: None,
        script: None,
    }
}

fn notice(machine: &str) -> SessionNotice {
    SessionNotice {
        machine: Some(machine.to_string()),
        session: "S".to_string(),
        kind: NoticeKind::Done,
        title: "Fix login bug".to_string(),
        by_user: false,
        again: false,
        quota_until: None,
        for_worker: false,
    }
}

fn body(pushed: &(Vec<u8>, String)) -> Value {
    serde_json::from_slice(&pushed.0).unwrap()
}

#[test]
fn a_remote_notice_takes_the_machines_name_on_the_list() {
    let list = [machine("m0", "other"), machine("m1", "dev-box")];
    let pushed = session_push(&notice("m1"), &list).unwrap();
    assert_eq!(
        body(&pushed),
        json!({"v": 1, "kind": "done", "session": "S", "title": "Fix login bug",
               "machine": {"id": "m1", "name": "dev-box"}})
    );
    assert_eq!(pushed.1, payload::remote_topic("m1", "S"));
    let pushed = session_push(&notice("m1"), &[machine("m1", "gpu")]).unwrap();
    assert_eq!(body(&pushed)["machine"]["name"], "gpu");
}

#[test]
fn a_notice_of_a_usage_limit_says_only_that() {
    let list = [machine("m1", "dev-box")];
    let mut here = SessionNotice {
        machine: None,
        kind: NoticeKind::Failed,
        by_user: true,
        ..notice("m1")
    };
    let mut there = notice("m1");
    there.kind = NoticeKind::Failed;
    for notice in [&mut here, &mut there] {
        let plain = body(&session_push(notice, &list).unwrap());
        assert_eq!(plain.get("reason"), None);
        notice.quota_until = Some(9000);
        let mut expected = plain;
        expected["reason"] = json!("quota");
        assert_eq!(body(&session_push(notice, &list).unwrap()), expected);
    }
}

#[test]
fn a_removed_machines_notice_is_not_sent() {
    assert_eq!(session_push(&notice("m1"), &[machine("m0", "other")]), None);
    assert_eq!(session_push(&notice("m1"), &[]), None);
}

fn plugin_notice() -> Value {
    json!({ "id": "01K", "event": "updated",
            "plugins": [{ "name": "jira", "version": null, "off": [] }] })
}

#[test]
fn a_machines_plugin_notice_takes_its_name() {
    let push = |list: &[MachineView]| remote_plugins_push(&plugin_notice(), "m1", list).unwrap();
    let pushed = push(&[machine("m0", "other"), machine("m1", "dev-box")]).unwrap();
    assert_eq!(
        body(&pushed),
        json!({ "v": 1, "kind": "plugins", "id": "01K", "event": "updated",
                "plugins": plugin_notice()["plugins"], "more": 0,
                "machine": { "id": "m1", "name": "dev-box" } })
    );
    assert_eq!(pushed.1, payload::topic("plugins-01K"));
    let pushed = push(&[machine("m1", "gpu")]).unwrap();
    assert_eq!(body(&pushed)["machine"]["name"], "gpu");
    assert_eq!(push(&[machine("m0", "other")]), None);
}

#[test]
fn an_odd_plugin_notice_is_dropped() {
    let mut data = plugin_notice();
    data["plugins"][0]["name"] = json!(["jira"]);
    assert_eq!(
        remote_plugins_push(&data, "m1", &[machine("m1", "dev-box")]),
        Err("Dropped a plugin notice from machine m1: it can't be read.".to_string())
    );
}

mod on_behalf {
    use std::sync::Mutex;
    use std::sync::mpsc::TryRecvError;

    use async_trait::async_trait;
    use hub_base::Db;
    use hub_base::clock::ManualClock;
    use hub_base::log::Log;
    use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

    use super::*;
    use crate::machines::tests::{harness, m1, row};
    use crate::push::NewSubscription;
    use crate::push::testing::TestBrowser;
    use crate::testing::push::{PushService, WAIT};

    struct Titles;

    #[async_trait]
    impl SessionNotes for Titles {
        async fn title_of(&self, id: &str) -> Result<Option<String>, String> {
            Ok(Some(format!("title of {id}")))
        }

        fn stopping(&self) -> watch::Receiver<bool> {
            let (sender, stopping) = watch::channel(false);
            std::mem::forget(sender);
            stopping
        }
    }

    #[derive(Default)]
    struct Gate {
        asked: Mutex<Vec<SessionNotice>>,
        shut_for: &'static str,
    }

    #[async_trait]
    impl NoticeGate for Gate {
        async fn decide(&self, notice: SessionNotice) -> Option<SessionNotice> {
            self.asked.lock().unwrap().push(notice.clone());
            match notice.session.as_str() {
                session if session == self.shut_for => None,
                "WORKER" => Some(needs_you(None, "LEAD")),
                _ => Some(notice),
            }
        }
    }

    struct Fixture {
        service: PushService,
        browser: TestBrowser,
        notices: UnboundedSender<Notice>,
        remote: UnboundedSender<FromRemote>,
        on_behalf: UnboundedSender<SessionNotice>,
        plugins: UnboundedSender<Value>,
        schedules: UnboundedSender<Value>,
        _notes: Arc<dyn SessionNotes>,
        bus: Arc<Bus>,
        dir: tempfile::TempDir,
    }

    impl Fixture {
        async fn new(gate: Arc<Gate>) -> Fixture {
            let dir = tempfile::tempdir().unwrap();
            let db = Db::new(crate::store::open(dir.path()).unwrap());
            let clock = Arc::new(ManualClock::new(1_700_000_000));
            db.call(|conn| {
                conn.execute(
                    "INSERT INTO login_sessions (id_hash, expires_at, extended_at, device_id)
                     VALUES ('a', 1800000000, 0, 'd')",
                    [],
                )
            })
            .await
            .unwrap();
            let push = Arc::new(Push::new(db, Log::new(dir.path()), clock));
            let (service, browser) = (PushService::start(), TestBrowser::new());
            let subscription = NewSubscription {
                endpoint: service.endpoint("phone"),
                p256dh: browser.p256dh().to_vec(),
                auth: browser.auth().to_vec(),
            };
            push.save("a", subscription).await.unwrap();
            let machines = harness(vec![row("m1", 1)]).machines;
            let bus = Arc::new(Bus::new());
            let notes: Arc<dyn SessionNotes> = Arc::new(Titles);
            let (notices, notices_rx) = unbounded_channel();
            let (remote, remote_rx) = unbounded_channel();
            let (plugins, plugins_rx) = unbounded_channel();
            let (schedules, schedules_rx) = unbounded_channel();
            let (on_behalf, on_behalf_rx) = unbounded_channel();
            let inputs = Inputs {
                remote: remote_rx,
                plugins: plugins_rx,
                schedules: schedules_rx,
                on_behalf: on_behalf_rx,
                gate: Some(gate),
                machines,
                bus: Arc::downgrade(&bus),
            };
            spawn(&notes, push, notices_rx, inputs);
            Fixture {
                service,
                browser,
                notices,
                remote,
                on_behalf,
                plugins,
                schedules,
                _notes: notes,
                bus,
                dir,
            }
        }

        fn pushed(&self) -> Value {
            let got = self.service.got.recv_timeout(WAIT).unwrap();
            got.payload(&self.browser)
        }
    }

    fn needs_you(machine: Option<String>, session: &str) -> SessionNotice {
        SessionNotice {
            machine,
            session: session.to_string(),
            title: format!("lead {session}"),
            kind: NoticeKind::NeedsYou,
            by_user: false,
            again: false,
            quota_until: None,
            for_worker: false,
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_notice_on_behalf_of_a_session_is_pushed_once_under_its_title() {
        let gate = Arc::new(Gate::default());
        let f = Fixture::new(gate.clone()).await;
        let (here, there) = (needs_you(None, "H"), needs_you(Some(m1()), "T"));
        f.on_behalf.send(here.clone()).unwrap();
        let expected = json!({"v": 1, "kind": "needs_you", "session": "H", "title": "lead H"});
        assert_eq!(f.pushed(), expected);
        f.on_behalf.send(there.clone()).unwrap();
        let name = row("m1", 1).name;
        let expected = json!({"v": 1, "kind": "needs_you", "session": "T", "title": "lead T",
                              "machine": {"id": "m1", "name": name}});
        assert_eq!(f.pushed(), expected);
        assert!(matches!(f.service.got.try_recv(), Err(TryRecvError::Empty)));
        assert_eq!(*gate.asked.lock().unwrap(), [here, there]);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_gate_is_asked_about_each_notice_of_its_own() {
        let gate = Arc::new(Gate {
            shut_for: "SHUT",
            ..Gate::default()
        });
        let f = Fixture::new(gate.clone()).await;
        let local = |session: &str, own| Notice {
            session: session.to_string(),
            kind: NoticeKind::Done,
            owner: None,
            own,
            by_user: false,
            again: false,
            quota_until: None,
        };
        f.notices.send(local("SHUT", true)).unwrap();
        f.notices.send(local("ELSEWHERE", false)).unwrap();
        f.remote
            .send(FromRemote::Session(needs_you(Some(m1()), "SHUT")))
            .unwrap();
        f.on_behalf.send(needs_you(None, "SHUT")).unwrap();
        while gate.asked.lock().unwrap().len() < 3 {
            tokio::task::yield_now().await;
        }
        f.notices.send(local("LAST", true)).unwrap();
        assert_eq!(f.pushed()["title"], "title of LAST");
        let asked = gate.asked.lock().unwrap();
        assert!(asked.iter().all(|notice| notice.session != "ELSEWHERE"));
        assert_eq!(asked.len(), 4);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_notice_goes_out_as_the_session_the_gate_names() {
        let f = Fixture::new(Arc::default()).await;
        let from_there = FromRemote::Session(needs_you(Some(m1()), "WORKER"));
        f.remote.send(from_there).unwrap();
        let got = f.service.got.recv_timeout(WAIT).unwrap();
        let expected = json!({"v": 1, "kind": "needs_you", "session": "LEAD",
                              "title": "lead LEAD"});
        assert_eq!(got.payload(&f.browser), expected);
        let topic = payload::topic("LEAD");
        assert_eq!(got.header("Topic"), Some(topic.as_str()));
    }

    fn daily_work() -> Value {
        json!({ "schedule": "01J", "name": "Daily work" })
    }

    fn pushed_daily_work() -> Value {
        json!({ "v": 1, "kind": "schedule", "schedule": "01J", "name": "Daily work" })
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_schedules_problem_is_pushed_without_an_event() {
        let f = Fixture::new(Arc::default()).await;
        let mut told = f.bus.subscribe(0, None);
        f.schedules.send(daily_work()).unwrap();
        assert_eq!(f.pushed(), pushed_daily_work());

        f.plugins.send(plugin_notice()).unwrap();
        assert_eq!(f.pushed()["kind"], "plugins");
        let done = Notice {
            session: "S".to_string(),
            kind: NoticeKind::Done,
            owner: None,
            own: true,
            by_user: false,
            again: false,
            quota_until: None,
        };
        f.notices.send(done).unwrap();
        assert_eq!(f.pushed()["title"], "title of S");
        for expected in ["hello", PLUGINS_NOTICE, "session.notice"] {
            assert_eq!(told.next().await.unwrap().kind, expected);
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_schedules_problem_it_cannot_read_is_only_logged() {
        let f = Fixture::new(Arc::default()).await;
        f.schedules.send(json!({ "name": "Daily work" })).unwrap();
        let odd_name = json!({ "schedule": "01J", "name": ["Daily work"] });
        f.schedules.send(odd_name).unwrap();
        f.schedules.send(daily_work()).unwrap();
        assert_eq!(f.pushed(), pushed_daily_work());
        let log = std::fs::read_to_string(f.dir.path().join("logs").join("core.log")).unwrap();
        let dropped = "Dropped a schedule notice: it can't be read.";
        assert_eq!(log.matches(dropped).count(), 2, "{log}");
    }

    #[tokio::test]
    async fn a_notice_is_told_with_its_owner() {
        let f = Fixture::new(Arc::default()).await;
        let mut told = f.bus.subscribe(0, None);
        for owner in ["self", "the label of a launch"] {
            let notice = Notice {
                session: "S".to_string(),
                kind: NoticeKind::Failed,
                owner: Some(owner.to_string()),
                own: false,
                by_user: true,
                again: false,
                quota_until: None,
            };
            f.notices.send(notice).unwrap();
            let event = loop {
                let event = told.next().await.unwrap();
                if event.kind == "session.notice" {
                    break json!(*event);
                }
            };
            let data = json!({"kind": "failed", "title": "title of S", "owner": owner,
                              "byUser": true});
            assert!(event["seq"].as_u64().unwrap() > 0, "{event}");
            let whole = json!({"machine": "local", "seq": event["seq"],
                               "type": "session.notice", "session": "S", "data": data});
            assert_eq!(event, whole);
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_slow_service_does_not_hold_others() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::new(crate::store::open(dir.path()).unwrap());
        let sign_ins = "INSERT INTO login_sessions (id_hash, expires_at, extended_at, device_id)
                        VALUES ('a', 1800000000, 0, 'd'), ('b', 1800000000, 0, 'e')";
        db.call(|c| c.execute(sign_ins, [])).await.unwrap();
        let clock = Arc::new(ManualClock::new(1_700_000_000));
        let longer_than_the_test = WAIT * 3;
        let push = Push::new(db, Log::new(dir.path()), clock)
            .with_timeouts(longer_than_the_test, longer_than_the_test);
        let (push, service) = (Arc::new(push), PushService::start());
        let browsers = [TestBrowser::new(), TestBrowser::new()];
        for (name, browser) in ["a", "b"].into_iter().zip(&browsers) {
            let subscription = NewSubscription {
                endpoint: service.endpoint(name),
                p256dh: browser.p256dh().to_vec(),
                auth: browser.auth().to_vec(),
            };
            push.save(name, subscription).await.unwrap();
        }
        let slow = service.hold("a");
        let own = needs_you(None, "S");
        let (body, topic) = session_push(&own, &[]).unwrap();
        let sending = tokio::time::timeout(WAIT, send(&push, body, topic));
        sending.await.expect("a slow service held up the sending");
        let mut got = [service.next(), service.next()];
        drop(slow);
        got.sort_by(|one, other| one.name.cmp(&other.name));
        assert_eq!((got[0].name.as_str(), got[1].name.as_str()), ("a", "b"));
        assert_eq!(got[1].payload(&browsers[1])["session"], "S");
    }
}
