use std::sync::Arc;

use hub_base::bus::Bus;
use hub_base::testing::START;
use tokio::task::JoinHandle;

use super::*;
use crate::machines::relay::{Buffers, RemoteEvent};
use crate::machines::tests::{Harness, harness};
use crate::messages::NO_ANSWER;
use crate::messages::tests::FakeInbox;
use crate::state::tests::state_with;
use crate::testing::socket::{FakeSocket, FarEnd, fake_socket};

fn cursors(query: &str) -> Option<Vec<Cursor>> {
    let uri: Uri = format!("/api/events?{query}").parse().unwrap();
    machine_cursors(&uri)
}

fn cursor(id: &str, run: &str, seq: u64) -> Cursor {
    Cursor {
        id: id.into(),
        run: run.into(),
        seq,
    }
}

#[test]
fn no_m_key_is_an_older_web_app() {
    assert_eq!(cursors("since=0"), None);
    assert_eq!(cursors("since=0&run=01JRUN&mm=a:b:1"), None);
}

#[test]
fn every_m_is_one_machines_cursor() {
    assert_eq!(
        cursors("since=3&run=R&m=m1:01JRUNA:12&m=m2:01JRUNB:0"),
        Some(vec![
            cursor("m1", "01JRUNA", 12),
            cursor("m2", "01JRUNB", 0)
        ])
    );
    assert_eq!(
        cursors("since=3&m=m1%3A01JRUNA%3A12"),
        Some(vec![cursor("m1", "01JRUNA", 12)])
    );
    assert_eq!(cursors("m=a:b:RUN:7"), Some(vec![cursor("a:b", "RUN", 7)]));
}

#[test]
fn an_empty_or_broken_m_is_left_out_but_still_says_newer() {
    assert_eq!(cursors("since=0&m="), Some(vec![]));
    for bad in [
        "m=m1",
        "m=m1:R",
        "m=m1:R:x",
        "m=m1:R:-1",
        "m=m1:R:",
        "m=:R:1",
        "m=m1::1",
        "m=m1:R:+1",
        "m=m1:R:99999999999999999999999",
    ] {
        assert_eq!(cursors(&format!("since=0&{bad}")), Some(vec![]), "{bad}");
    }
    assert_eq!(
        cursors("since=0&m=bad&m=m1:R:4"),
        Some(vec![cursor("m1", "R", 4)])
    );
}

fn relay(query: &str) -> bool {
    let uri: Uri = format!("/api/events?{query}").parse().unwrap();
    says_relay(&uri)
}

#[test]
fn only_relay_1_is_a_relay() {
    assert!(relay("since=0&relay=1"));
    assert!(relay("since=0&m=m1:R:1&relay=1&m=m2:R:2"));
    for query in [
        "since=0",
        "since=0&relay=0",
        "since=0&relay=true",
        "since=0&relay=",
        "since=0&relay",
        "since=0&relay=01",
        "since=0&relays=1",
    ] {
        assert!(!relay(query), "{query}");
    }
}

#[test]
fn viewers_is_a_whole_number_from_0() {
    assert_eq!(viewers(r#"{"type":"viewers","browsers":0}"#), Some(0));
    assert_eq!(viewers(r#"{"type":"viewers","browsers":2}"#), Some(2));
    assert_eq!(
        viewers(r#"{"browsers":1,"type":"viewers","more":true}"#),
        Some(1)
    );
    for text in [
        r#"{"type":"viewers","browsers":-1}"#,
        r#"{"type":"viewers","browsers":"1"}"#,
        r#"{"type":"viewers","browsers":1.5}"#,
        r#"{"type":"viewers","browsers":null}"#,
        r#"{"type":"viewers"}"#,
        r#"{"type":"other","browsers":1}"#,
        r#"{"browsers":1}"#,
        r#"[{"type":"viewers","browsers":1}]"#,
        "not json",
        "",
    ] {
        assert_eq!(viewers(text), None, "{text}");
    }
}

#[tokio::test]
async fn the_resync_of_a_machine_is_sent_before_its_new_events() {
    for _ in 0..50 {
        let bus = Bus::new();
        let mut buffers = Buffers::new(16);
        let mut feed = Feed {
            local: bus.subscribe(0, None),
            remote: Some(buffers.subscribe(&[])),
        };
        buffers.push(RemoteEvent {
            machine: "m1".into(),
            seq: 1,
            kind: "session.text".into(),
            session: None,
            data: json!({}),
            is_new: true,
        });
        bus.publish("machine.resync", None, json!({"id": "m1"}));
        let mut sent = Vec::new();
        for _ in 0..3 {
            let event = feed.next().await.unwrap().unwrap();
            let event: serde_json::Value = serde_json::from_str(&event).unwrap();
            sent.push(event["type"].as_str().unwrap().to_string());
        }
        assert_eq!(sent, ["hello", "machine.resync", "session.text"]);
    }
}

const A_WHILE: Duration = Duration::from_secs(600);

#[derive(Clone, Copy)]
enum Peer {
    Relay,
    Cli,
    Browser,
}

struct Open {
    h: Harness,
    state: MachinesState,
    far: FarEnd<Message>,
    task: JoinHandle<Option<u16>>,
}

impl Open {
    async fn to(peer: Peer) -> Open {
        let h = harness(Vec::new());
        let state = state_with(&h, Arc::default()).await;
        let sign_in = matches!(peer, Peer::Browser).then(|| "a".to_string());
        if sign_in.is_some() {
            let insert = "INSERT INTO login_sessions (id_hash, expires_at, extended_at, device_id)
                          VALUES ('a', ?1, 0, 'd')";
            let signed_in = h.db.call(move |c| c.execute(insert, [START + 86_400]));
            signed_in.await.unwrap();
            state.auth.locks.unlock("a", START);
        }
        let (mut socket, far): (FakeSocket<Message, axum::Error>, _) = fake_socket();
        let subscription = Feed {
            local: state.bus.subscribe(0, None),
            remote: None,
        };
        let (streaming, mut relay) = (state.clone(), None);
        if matches!(peer, Peer::Relay) {
            relay = Some(connect_relay(&state));
        }
        let task = tokio::spawn(async move {
            stream(&mut socket, subscription, &streaming, sign_in, &mut relay).await
        });
        Open {
            h,
            state,
            far,
            task,
        }
    }

    fn relays(&self) -> usize {
        *self.state.relays.count().borrow()
    }

    fn browsers(&self) -> usize {
        *self.state.browsers.borrow()
    }

    fn timed_out(&self) -> bool {
        self.h.log_text().contains(RELAY_PONG_TIMEOUT_LOG)
    }

    fn says(&self, message: Message) {
        self.far.says.send(message).unwrap();
    }
}

#[tokio::test(start_paused = true)]
async fn a_relay_answering_no_ping_is_closed() {
    let open = Open::to(Peer::Relay).await;
    assert_eq!(open.relays(), 1);
    let start = Instant::now();
    let (relays, h) = (open.state.relays.clone(), open.h);
    assert_eq!(open.task.await.unwrap(), Some(1001));
    assert_eq!(start.elapsed(), RELAY_PONG_TIMEOUT);
    assert!(h.log_text().contains(RELAY_PONG_TIMEOUT_LOG));
    assert_eq!(*relays.count().borrow(), 0);
}

#[tokio::test(start_paused = true)]
async fn a_relay_answering_pings_stays() {
    let mut open = Open::to(Peer::Relay).await;
    let until = Instant::now() + A_WHILE;
    let mut pings = 0;
    while let Ok(sent) = tokio::time::timeout_at(until, open.far.got.recv()).await {
        if let Message::Ping(data) = sent.expect("the socket is open") {
            pings += 1;
            open.says(Message::Pong(data));
        }
    }
    assert!(pings > 1, "{pings}");
    assert!(!open.task.is_finished());
    assert_eq!(open.relays(), 1);
    assert!(!open.timed_out());
}

#[tokio::test(start_paused = true)]
async fn a_browser_is_not_checked_for_pongs() {
    let open = Open::to(Peer::Browser).await;
    tokio::time::sleep(A_WHILE).await;
    assert!(!open.task.is_finished());
    assert!(!open.timed_out());
}

#[tokio::test(start_paused = true)]
async fn viewers_from_others_are_dropped() {
    for (peer, counted) in [(Peer::Relay, 1), (Peer::Cli, 0), (Peer::Browser, 0)] {
        let mut open = Open::to(peer).await;
        let before = open.state.browsers.subscribe();
        open.says(Message::Text(r#"{"type":"viewers","browsers":1}"#.into()));
        open.state.bus.publish("mark", None, json!({}));
        while !matches!(open.far.got.recv().await, Some(Message::Text(text)) if text.contains("mark"))
        {
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
        assert_eq!(open.browsers(), counted);
        assert_eq!(before.has_changed().unwrap(), counted > 0);
        assert!(!open.task.is_finished());
    }
}

fn asks_its_owner(state: &MachinesState) {
    let inbox = FakeInbox::default();
    inbox.owned_by(Some("the label of its launch"));
    state.set_inbox(Arc::new(inbox));
    let messages = state.messages.clone();
    tokio::spawn(async move {
        let args = json!({"session": "MING", "text": "a secret"});
        messages.call("S", "send_message", args, NO_ANSWER).await
    });
}

#[tokio::test(start_paused = true)]
async fn only_the_owner_gets_to_know_what_is_asked() {
    for peer in [Peer::Relay, Peer::Cli, Peer::Browser] {
        let mut open = Open::to(peer).await;
        let _of_the_owner = open.state.relays.connect();
        asks_its_owner(&open.state);
        tokio::time::sleep(Duration::from_millis(1)).await;
        assert_eq!(open.state.messages.requests().open().len(), 1);
        open.state.bus.publish("mark", None, json!({}));
        tokio::time::sleep(Duration::from_millis(1)).await;
        let mut told = Vec::new();
        while let Ok(message) = open.far.got.try_recv() {
            if let Message::Text(text) = message {
                told.push(serde_json::from_str::<serde_json::Value>(&text).unwrap());
            }
        }
        let kinds: Vec<&str> = told.iter().map(|e| e["type"].as_str().unwrap()).collect();
        if let Peer::Relay = peer {
            assert_eq!(kinds, ["hello", "hub.request", "mark"]);
            let id = told[1]["data"]["id"].as_str().unwrap();
            let data = json!({"id": id, "owner": "the label of its launch"});
            assert_eq!(told[1], json!({"type": "hub.request", "data": data}));
        } else {
            assert_eq!(kinds, ["hello", "mark"]);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_request_open_when_the_owner_comes_back_is_said_again() {
    let h = harness(Vec::new());
    let state = state_with(&h, Arc::default()).await;
    let mut before = connect_relay(&state);
    asks_its_owner(&state);
    let told = before.said().await;
    drop(before);
    let mut again = connect_relay(&state);
    assert_eq!(again.said().await, told);
}

#[tokio::test]
async fn a_change_missed_while_away() {
    let h = harness(Vec::new());
    let state = state_with(&h, Arc::default()).await;
    let changes = state.services.changed();
    assert!(!changes.has_changed().unwrap());
    let _relay = connect_relay(&state);
    assert!(changes.has_changed().unwrap());
}
