use axum::body::Bytes;
use hub_base::auth::sha256_hex;
use hub_base::log::Log;
use serde_json::json;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

use super::super::tests::{Harness, harness, m1, row, status_json};
use super::*;
use crate::launches::Kind;
use crate::launches::tests::launches;
use crate::push::NoticeKind;
use crate::push::SessionNotice;
use crate::relays::Relays;
use crate::service_tools::ServiceTools;
use crate::testing::remote::{Answer, serve};

fn event(id: &str, seq: u64) -> RemoteEvent {
    RemoteEvent {
        machine: id.to_string(),
        seq,
        kind: "session.text".to_string(),
        session: Some("S1".to_string()),
        data: json!({"n": seq}),
        is_new: true,
    }
}

fn cursor(id: &str, run: &str, seq: u64) -> Cursor {
    Cursor {
        id: id.to_string(),
        run: run.to_string(),
        seq,
    }
}

fn buffers_with(id: &str, run: &str, n: u64) -> Buffers {
    let mut b = Buffers::new(16);
    b.hello(id, run);
    for seq in 1..=n {
        b.push(event(id, seq));
    }
    b
}

fn backlog_seqs(s: &RemoteSubscription) -> Vec<u64> {
    s.backlog.iter().map(|e| e.seq).collect()
}

#[test]
fn each_machine_keeps_its_last_ten_thousand() {
    let mut b = buffers_with("m1", "R1", BUFFER as u64 + 1);
    b.hello("m2", "R2");
    b.push(event("m2", 1));
    let m1 = &b.kept["m1"];
    assert_eq!(m1.buffer.len(), BUFFER);
    assert_eq!(m1.buffer.front().unwrap().seq, 2);
    assert_eq!(m1.buffer.back().unwrap().seq, BUFFER as u64 + 1);
    assert_eq!(b.kept["m2"].buffer.len(), 1);
    let s = b.subscribe(&[cursor("m1", "R1", 0), cursor("m2", "R2", 0)]);
    assert_eq!(s.resync, ["m1"]);
    assert_eq!(backlog_seqs(&s), [1]);
    let s = b.subscribe(&[cursor("m1", "R1", 1)]);
    assert_eq!(s.backlog.len(), BUFFER);
}

#[test]
fn a_cursor_of_the_same_run_gets_what_came_after_it() {
    let b = buffers_with("m1", "R1", 5);
    let s = b.subscribe(&[cursor("m1", "R1", 2)]);
    assert_eq!(backlog_seqs(&s), [3, 4, 5]);
    assert!(s.resync.is_empty());
    assert_eq!(
        s.runs,
        BTreeMap::from([("m1".to_string(), "R1".to_string())])
    );
    let s = b.subscribe(&[cursor("m1", "R1", 5)]);
    assert!(s.backlog.is_empty() && s.resync.is_empty());
}

#[test]
fn another_run_or_no_cursor_reads_the_machine_again() {
    let b = buffers_with("m1", "R1", 5);
    let s = b.subscribe(&[cursor("m1", "R0", 2)]);
    assert_eq!(s.resync, ["m1"]);
    assert!(s.backlog.is_empty());
    let s = b.subscribe(&[]);
    assert_eq!(s.resync, ["m1"]);
    let s = b.subscribe(&[cursor("other", "R1", 2)]);
    assert_eq!(s.resync, ["m1"]);
}

#[test]
fn a_paused_machine_is_neither_listed_nor_read_again() {
    let mut b = buffers_with("m1", "R1", 5);
    b.pause("m1");
    let s = b.subscribe(&[]);
    assert!(s.runs.is_empty() && s.resync.is_empty() && s.backlog.is_empty());
    assert_eq!(b.cursor("m1"), (5, Some("R1".to_string())));
    assert!(!b.hello("m1", "R1"));
    assert_eq!(b.kept["m1"].buffer.len(), 5);
    assert!(b.hello("m1", "R2"));
    assert!(b.kept["m1"].buffer.is_empty());
    assert_eq!(b.cursor("m1"), (0, Some("R2".to_string())));
    b.forget("m1");
    assert_eq!(b.cursor("m1"), (0, None));
}

#[test]
fn resync_drops_the_kept_events_and_counts_from_its_seq() {
    let mut b = buffers_with("m1", "R1", 5);
    b.resync("m1", 40);
    assert!(b.kept["m1"].buffer.is_empty());
    assert_eq!(b.cursor("m1"), (40, Some("R1".to_string())));
    assert!(b.subscribe(&[cursor("m1", "R1", 40)]).resync.is_empty());
    assert_eq!(b.subscribe(&[cursor("m1", "R1", 5)]).resync, ["m1"]);
}

#[tokio::test]
async fn new_events_reach_a_subscriber_after_its_backlog() {
    let mut b = buffers_with("m1", "R1", 2);
    let mut s = b.subscribe(&[cursor("m1", "R1", 1)]);
    b.push(event("m1", 3));
    assert_eq!(s.next().await.unwrap().seq, 2);
    assert_eq!(s.next().await.unwrap().seq, 3);
}

#[test]
fn a_relayed_event_is_the_remotes_with_the_machine_id() {
    let e = event("m1", 7);
    assert_eq!(
        serde_json::to_value(&e).unwrap(),
        json!({"machine": "m1", "seq": 7, "type": "session.text", "session": "S1",
               "data": {"n": 7}})
    );
}

#[test]
fn viewers_are_told_again_between_none_and_some() {
    assert!(viewers_due(0, 1));
    assert!(viewers_due(2, 0));
    assert!(!viewers_due(1, 2));
    assert!(!viewers_due(2, 1));
    assert!(!viewers_due(0, 0));
}

#[test]
fn the_viewers_message() {
    let Message::Text(text) = viewers(2) else {
        panic!("not text");
    };
    assert_eq!(
        serde_json::from_str::<Value>(&text).unwrap(),
        json!({"type": "viewers", "browsers": 2})
    );
}

fn new_ones(cut: &Cut, seqs: &[u64]) -> Vec<bool> {
    seqs.iter().map(|&seq| cut.is_new(seq)).collect()
}

#[test]
fn the_notices_up_to_the_first_hello_are_not_new() {
    let mut cut = Cut::default();
    assert!(!cut.is_new(1), "before any hello");
    cut.hello("R1", Some(10));
    assert_eq!(new_ones(&cut, &[8, 10, 11]), [false, false, true]);
    cut.hello("R1", Some(15));
    assert_eq!(new_ones(&cut, &[12, 13, 16]), [true, true, true]);
}

#[test]
fn a_remote_that_started_over_moves_the_cut() {
    let mut cut = Cut::default();
    cut.hello("R1", Some(10));
    cut.hello("R2", Some(3));
    cut.resync();
    assert_eq!(new_ones(&cut, &[2, 4]), [false, true]);
    cut.hello("R2", Some(9));
    assert_eq!(new_ones(&cut, &[8]), [true]);
    cut.resync();
    assert_eq!(new_ones(&cut, &[8, 9, 10]), [false, false, true]);
    cut.hello("R3", Some(5));
    assert_eq!(new_ones(&cut, &[5, 6]), [false, true]);
}

#[test]
fn each_connected_period_has_its_own_cut() {
    let mut cut = Cut::default();
    cut.hello("R1", Some(10));
    drop(cut);
    let mut cut = Cut::default();
    cut.hello("R1", Some(20));
    assert_eq!(new_ones(&cut, &[18, 21]), [false, true]);
}

#[test]
fn a_hello_without_a_seq_makes_no_notice_new() {
    let mut cut = Cut::default();
    cut.hello("R1", None);
    assert_eq!(new_ones(&cut, &[1, 100]), [false, false]);
    let mut cut = Cut::default();
    cut.hello("R1", Some(10));
    cut.hello("R1", None);
    assert_eq!(new_ones(&cut, &[11]), [false]);
}

fn notice_event(session: Option<&str>, data: Value) -> RemoteEvent {
    RemoteEvent {
        machine: "m1".to_string(),
        seq: 11,
        kind: NOTICE.to_string(),
        session: session.map(str::to_string),
        data,
        is_new: true,
    }
}

#[test]
fn a_well_formed_notice_is_taken() {
    let event = notice_event(Some("S"), json!({"kind": "needs_you", "title": "Fix it"}));
    assert_eq!(
        remote_notice(&event),
        Ok(SessionNotice {
            machine: Some("m1".to_string()),
            session: "S".to_string(),
            kind: NoticeKind::NeedsYou,
            title: "Fix it".to_string(),
            by_user: false,
            again: false,
            quota_until: None,
            for_worker: false,
        })
    );
    for (word, kind) in [("done", NoticeKind::Done), ("failed", NoticeKind::Failed)] {
        let event = notice_event(Some("S"), json!({"kind": word, "title": ""}));
        assert_eq!(remote_notice(&event).unwrap().kind, kind);
    }
}

#[test]
fn a_notice_says_more_when_its_hub_does() {
    let taken = |data: Value| {
        let notice = remote_notice(&notice_event(Some("S"), data)).unwrap();
        (notice.by_user, notice.again, notice.quota_until)
    };
    let whole = json!({"kind": "failed", "byUser": true, "again": true, "quotaUntil": 9000});
    assert_eq!(taken(whole), (true, true, Some(9000)));
    let odd = json!({"kind": "failed", "byUser": 1, "again": "yes", "quotaUntil": "9000"});
    for data in [json!({"kind": "failed"}), odd] {
        assert_eq!(taken(data), (false, false, None));
    }
}

#[test]
fn a_missing_or_odd_title_is_none() {
    for data in [json!({"kind": "done"}), json!({"kind": "done", "title": 7})] {
        let notice = remote_notice(&notice_event(Some("S"), data)).unwrap();
        assert_eq!((notice.kind, notice.title.as_str()), (NoticeKind::Done, ""));
    }
}

#[test]
fn an_unknown_kind_or_odd_data_is_dropped_and_logged_without_the_title() {
    let newer = remote_notice(&notice_event(
        Some("S"),
        json!({"kind": "later", "title": "x"}),
    ))
    .unwrap_err();
    assert_eq!(
        newer,
        "Dropped a notice from machine m1: unknown kind \"later\"."
    );
    let odd = remote_notice(&notice_event(Some("S"), json!(["later", "x"]))).unwrap_err();
    assert_eq!(
        odd,
        "Dropped a notice from machine m1: its data is not an object."
    );
    let nowhere =
        remote_notice(&notice_event(None, json!({"kind": "done", "title": "x"}))).unwrap_err();
    assert_eq!(
        nowhere,
        "Dropped a notice from machine m1: no session for kind \"done\"."
    );
}

#[tokio::test]
async fn only_a_notice_of_this_hubs_session_is_taken() {
    let (_dir, launches, _) = launches();
    launches
        .keep(&"m1".to_string(), Kind::Session, "S:ours")
        .await;
    let ours = sha256_hex("ours");
    let from = |machine: &str, session: &str, owner: Value| {
        let data = json!({"kind": "done", "title": "x", "owner": owner});
        RemoteEvent {
            machine: machine.to_string(),
            ..notice_event(Some(session), data)
        }
    };
    let event = from("m1", "S", json!(ours));
    let taken = own_notice(&launches, &event).await.unwrap();
    assert_eq!(taken, Some(remote_notice(&event).unwrap()));

    for event in [
        from("m1", "S", json!("self")),
        from("m1", "S", json!(sha256_hex("another"))),
        from("m1", "S", json!("ours")),
        from("m1", "S", Value::Null),
        from("m2", "S", json!(ours)),
        from("m1", "S2", json!(ours)),
    ] {
        let taken = own_notice(&launches, &event).await;
        assert_eq!(taken, Ok(None), "{event:?}");
    }
}

#[test]
fn failed_opens_are_checked_once_they_went_on_for_down_for() {
    let start = Instant::now();
    let mut outage = Outage::default();
    assert!(!outage.failed(start));
    assert!(!outage.failed(start + Duration::from_secs(1)));
    assert!(!outage.failed(start + DOWN_FOR - Duration::from_millis(1)));
    assert!(outage.failed(start + DOWN_FOR));
    assert!(outage.failed(start + DOWN_FOR + Duration::from_secs(5)));
}

#[test]
fn an_open_socket_starts_the_outage_over() {
    let start = Instant::now();
    let mut outage = Outage::default();
    assert!(!outage.failed(start));
    outage.clear();
    assert!(!outage.failed(start + DOWN_FOR));
    assert!(!outage.failed(start + DOWN_FOR + Duration::from_secs(7)));
    assert!(outage.failed(start + DOWN_FOR * 2));
}

struct Fixture {
    h: Harness,
    relay: Relay,
    _notices: UnboundedReceiver<FromRemote>,
}

impl Fixture {
    fn new() -> Fixture {
        let h = harness(vec![row("m1", 1)]);
        let log = Log::new(h.dir.path());
        let browsers = watch::Sender::new(0);
        let relays = Relays::new(browsers.clone(), Duration::ZERO);
        let services = Arc::new(ServiceTools::new(log.clone()));
        let messages = Messages::new(log, relays, services, Duration::ZERO, Duration::ZERO);
        let (sender, notices) = unbounded_channel();
        let relay = Relay::start(
            h.machines.clone(),
            Weak::new(),
            sender,
            Arc::new(messages),
            browsers.subscribe(),
            16,
        );
        Fixture {
            h,
            relay,
            _notices: notices,
        }
    }

    fn list(&self) -> Coalesced {
        Coalesced::spawn(cache::EVERY, async || {})
    }

    fn last_state(&self) -> Value {
        let events = self.h.events.lock().unwrap();
        let mut states = events.iter().filter(|(kind, _)| kind == "machine.state");
        states.next_back().unwrap().1.clone()
    }

    fn task(&self) -> Option<tokio::task::Id> {
        let tasks = locked(&self.relay.inner.tasks);
        tasks.get("m1").map(JoinHandle::id)
    }
}

fn first_period() -> Period {
    Period {
        announce: true,
        cut: Cut::default(),
    }
}

fn hello(run: &str) -> String {
    json!({"machine": "local", "seq": 0, "type": "hello", "session": null, "data": {"run": run}})
        .to_string()
}

#[tokio::test]
async fn the_state_said_again_keeps_the_relay_that_runs() {
    let f = Fixture::new();
    let remote = serve(|_, _| Answer::json(404, "{}")).await;
    f.h.connect_to("m1", &remote).await;
    let connected = f.last_state();
    f.relay.on_state(&connected);
    let begun = f.task();
    assert!(begun.is_some());
    f.relay.on_state(&connected);
    f.relay.reconcile();
    assert_eq!(f.task(), begun);

    f.h.machines.disconnect(&m1(), Reason::Disconnected).await;
    f.relay.on_state(&f.last_state());
    assert_eq!(f.task(), None);
}

#[tokio::test(start_paused = true)]
async fn a_remote_core_started_over_as_another_version_is_read_again() {
    let mut f = Fixture::new();
    let _forward = f.h.connected("m1", "hub-m1").await;
    let (mut period, mut announced, list) = (first_period(), false, f.list());
    for run in ["R1", "R1"] {
        let hello = hello(run);
        let taking = f
            .relay
            .take("m1", &hello, &mut period, &mut announced, &list);
        taking.await;
        f.h.settle().await;
        f.h.no_more_calls();
    }
    let hello = hello("R2");
    let taking = f
        .relay
        .take("m1", &hello, &mut period, &mut announced, &list);
    taking.await;
    let status = status_json(Some("hub-m1"), json!(true), false);
    let hub = json!({"api": hub_base::API_VERSION, "version": "0.0.3", "pid": 2});
    let hub = (200, Bytes::from(hub.to_string()));
    f.h.after_forward_as(&status, "tok-2", hub).await;
    f.h.settle().await;

    let state = f.last_state();
    let told = ["state", "remoteVersion", "compatible"].map(|key| state[key].clone());
    assert_eq!(told, [json!("connected"), json!("0.0.3"), json!(true)]);
    let view = f.h.view("m1");
    assert_eq!(view.remote_version.as_deref(), Some("0.0.3"));
    let Route::Up { token, .. } = f.h.machines.route(&m1()) else {
        panic!("m1 is not up");
    };
    assert_eq!(token, "tok-2");
}
