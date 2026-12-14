//! The remote machines' events relayed into this core (DESIGN-33 I5) and the session list kept
//! for when a machine is offline. The remote is another core in this process (`connect_to`) or
//! a fake event socket written here.

#![cfg(feature = "test-hooks")]

mod common;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::ws::{Message, WebSocketUpgrade};
use axum::extract::{RawQuery, State};
use axum::response::IntoResponse;
use axum::routing::get;
use common::machines::{connect_route, connect_to, eventually, route_to};
use common::{Socket, TestCore, next, try_connect};
use hub_core::machines::Route;
use hub_core::machines::relay::Cursor;
use serde_json::{Value, json};

/// The local events from the start of this run, until `done`.
fn local_events(c: &TestCore, mut done: impl FnMut(&[Value]) -> bool) -> Vec<Value> {
    let mut socket = try_connect(c, "since=0", &[("Authorization", &c.bearer())]).unwrap();
    assert_eq!(next(&mut socket)["type"], "hello");
    let mut events = Vec::new();
    while !done(&events) {
        events.push(next(&mut socket));
    }
    events
}

fn of_machine<'a>(events: &'a [Value], kind: &str, id: &str) -> Vec<&'a Value> {
    events
        .iter()
        .filter(|e| e["type"] == kind && e["data"]["id"] == id)
        .collect()
}

fn cache_of(c: &TestCore, id: &str) -> Option<String> {
    c.db()
        .query_row(
            "SELECT sessions_cache FROM machines WHERE id = ?1",
            [id],
            |r| r.get(0),
        )
        .unwrap()
}

fn sessions_of(c: &TestCore) -> Value {
    c.req(
        "GET",
        "/api/sessions",
        &[("Authorization", &c.bearer())],
        None,
    )
    .json()
}

#[test]
fn the_session_list_is_kept_and_follows_the_remotes_changes() {
    let a = TestCore::start(&[]);
    let b = TestCore::start(&[]);
    connect_to(&a, "m1", &b);
    let cached = || cache_of(&a, "m1").map(|c| serde_json::from_str::<Value>(&c).unwrap());
    eventually(
        Duration::from_secs(5),
        "the list read on connecting",
        || cached() == Some(sessions_of(&b)),
    );

    // A change on B: the list is read again (its `seq` is B's newest).
    let start = Instant::now();
    b.sessions()
        .publish("session.added", Some("S1"), json!({"id": "S1"}));
    eventually(
        Duration::from_secs(5),
        "the list after session.added",
        || cached() == Some(sessions_of(&b)),
    );
    // Read at once when the last read is more than two seconds old, else within two seconds.
    assert!(
        start.elapsed() < Duration::from_secs(3),
        "{:?}",
        start.elapsed()
    );
    assert_eq!(cached().unwrap()["seq"], b.sessions().seq());
}

/// How a fake remote's event socket goes, per connection (from 0): the messages it sends, and
/// whether it then closes.
type Script = Arc<dyn Fn(usize) -> (Vec<Value>, bool) + Send + Sync>;

#[derive(Default)]
struct Noted {
    /// The query of each event socket opened.
    queries: Vec<String>,
    /// How many times `GET /api/sessions` was read.
    lists: usize,
}

struct FakeEvents {
    port: u16,
    noted: Arc<Mutex<Noted>>,
}

impl FakeEvents {
    fn queries(&self) -> Vec<String> {
        self.noted.lock().unwrap().queries.clone()
    }

    fn lists(&self) -> usize {
        self.noted.lock().unwrap().lists
    }
}

fn hello(run: &str) -> Value {
    json!({"machine": "local", "seq": 0, "type": "hello", "session": null, "data": {"run": run}})
}

fn remote_event(seq: u64, kind: &str) -> Value {
    json!({"machine": "local", "seq": seq, "type": kind, "session": "S1", "data": {"n": seq}})
}

fn fake_events(c: &TestCore, script: Script) -> FakeEvents {
    let noted: Arc<Mutex<Noted>> = Arc::default();
    let state = (noted.clone(), script);
    let app = axum::Router::new()
        .route(
            "/api/events",
            get(
                |State((noted, script)): State<(Arc<Mutex<Noted>>, Script)>,
                 RawQuery(query): RawQuery,
                 upgrade: WebSocketUpgrade| async move {
                    let n = {
                        let mut noted = noted.lock().unwrap();
                        noted.queries.push(query.unwrap_or_default());
                        noted.queries.len() - 1
                    };
                    let (messages, close) = script(n);
                    upgrade.on_upgrade(move |mut socket| async move {
                        for m in messages {
                            if socket
                                .send(Message::Text(m.to_string().into()))
                                .await
                                .is_err()
                            {
                                return;
                            }
                        }
                        if close {
                            let _ = socket.send(Message::Close(None)).await;
                            return;
                        }
                        while let Some(Ok(_)) = socket.recv().await {}
                    })
                },
            ),
        )
        .route(
            "/api/sessions",
            get(
                |State((noted, _)): State<(Arc<Mutex<Noted>>, Script)>| async move {
                    noted.lock().unwrap().lists += 1;
                    axum::Json(json!({"sessions": [], "seq": 0, "run": "R"})).into_response()
                },
            ),
        )
        .with_state(state);
    let port = c.rt.block_on(async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        port
    });
    FakeEvents { port, noted }
}

#[test]
fn a_burst_of_list_changes_is_read_at_most_every_two_seconds() {
    let a = TestCore::start(&[]);
    let fake = fake_events(
        &a,
        Arc::new(|_| {
            let mut messages = vec![hello("R1")];
            messages.extend((1..=10).map(|seq| remote_event(seq, "session.updated")));
            messages.push(remote_event(11, "session.text"));
            (messages, false)
        }),
    );
    connect_route(&a, "m1", route_to(fake.port, "t"));
    eventually(Duration::from_secs(5), "the first read", || {
        fake.lists() >= 1
    });
    // The ten changes came right after the read on connecting: one more read, two seconds on.
    std::thread::sleep(Duration::from_millis(3500));
    assert_eq!(fake.lists(), 2);
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(fake.lists(), 2);
}

#[test]
fn streamed_events_do_not_read_the_list_again() {
    let a = TestCore::start(&[]);
    let fake = fake_events(
        &a,
        Arc::new(|_| {
            let mut messages = vec![hello("R1")];
            messages.extend((1..=5).map(|seq| remote_event(seq, "session.text")));
            (messages, false)
        }),
    );
    connect_route(&a, "m1", route_to(fake.port, "t"));
    eventually(Duration::from_secs(5), "the events relayed", || {
        a.relay()
            .subscribe(&[Cursor {
                id: "m1".into(),
                run: "R1".into(),
                seq: 0,
            }])
            .resync
            .is_empty()
    });
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(fake.lists(), 1);
}

#[test]
fn a_remote_event_comes_after_the_machine_connected_and_resync() {
    let a = TestCore::start(&[]);
    let b = TestCore::start(&[]);
    connect_to(&a, "m1", &b);
    let events = local_events(&a, |events| {
        !of_machine(events, "machine.resync", "m1").is_empty()
    });
    let connected = of_machine(&events, "machine.state", "m1");
    let resync = of_machine(&events, "machine.resync", "m1");
    assert_eq!(connected.len(), 1);
    assert_eq!(connected[0]["data"]["state"], "connected");
    assert!(connected[0]["seq"].as_u64() < resync[0]["seq"].as_u64());
    assert_eq!(
        resync[0],
        &json!({"machine": "local", "seq": resync[0]["seq"], "type": "machine.resync",
                "session": null, "data": {"id": "m1"}})
    );
    let b_run = b.sessions().run().to_string();
    assert_eq!(a.relay().runs().get("m1"), Some(&b_run));

    let mut relayed = a.relay().subscribe(&[Cursor {
        id: "m1".into(),
        run: b_run,
        seq: b.sessions().seq(),
    }]);
    let seq = b
        .sessions()
        .publish("session.text", Some("S1"), json!({"text": "hi"}));
    let event =
        a.rt.block_on(async { tokio::time::timeout(Duration::from_secs(5), relayed.next()).await })
            .unwrap()
            .unwrap();
    assert_eq!(
        serde_json::to_value(&*event).unwrap(),
        json!({"machine": "m1", "seq": seq, "type": "session.text", "session": "S1",
               "data": {"text": "hi"}})
    );
}

#[test]
fn a_lost_event_socket_is_opened_again_from_where_it_was() {
    let a = TestCore::start(&[]);
    let fake = fake_events(
        &a,
        Arc::new(|n| match n {
            0 => (
                vec![
                    hello("R1"),
                    remote_event(1, "session.text"),
                    remote_event(2, "session.text"),
                ],
                true,
            ),
            _ => (
                vec![
                    hello("R2"),
                    json!({"machine": "local", "seq": 5, "type": "resync", "session": null,
                           "data": {}}),
                ],
                false,
            ),
        }),
    );
    let mut watch = try_connect(&a, "since=0", &[("Authorization", &a.bearer())]).unwrap();
    assert_eq!(next(&mut watch)["type"], "hello");
    let opened = Instant::now();
    connect_route(&a, "m1", route_to(fake.port, "t"));
    eventually(Duration::from_secs(10), "the second socket", || {
        fake.queries().len() >= 2
    });
    assert!(
        opened.elapsed() >= Duration::from_millis(900),
        "{:?}",
        opened.elapsed()
    );
    let queries = fake.queries();
    assert_eq!(queries[0], "since=0");
    assert_eq!(queries[1], "since=2&run=R1");

    // connected, resync for connecting, resync for the new run; no other state.
    let mut events = Vec::new();
    while of_machine(&events, "machine.resync", "m1").len() < 2 {
        events.push(next(&mut watch));
    }
    let kinds: Vec<&str> = events
        .iter()
        .filter(|e| e["data"]["id"] == "m1")
        .map(|e| e["type"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["machine.state", "machine.resync", "machine.resync"]);
    assert_eq!(a.relay().runs().get("m1").map(String::as_str), Some("R2"));
    let relay = a.relay();
    let old = relay.subscribe(&[Cursor {
        id: "m1".into(),
        run: "R1".into(),
        seq: 0,
    }]);
    assert_eq!(old.resync, ["m1"]);
    let current = relay.subscribe(&[Cursor {
        id: "m1".into(),
        run: "R2".into(),
        seq: 5,
    }]);
    assert!(current.resync.is_empty());
    assert_eq!(
        a.machines().get(&"m1".to_string()).unwrap().state,
        hub_core::machines::MachineState::Connected
    );
    // No more resync or state for m1 while nothing changes.
    expect_quiet(&mut watch, "m1", Duration::from_millis(1500));
}

/// Reads `socket` for `within`; fails on any event about `id`.
fn expect_quiet(socket: &mut Socket, id: &str, within: Duration) {
    let stream = socket.get_mut();
    stream.set_read_timeout(Some(within)).unwrap();
    loop {
        match common::read_message(socket) {
            Ok(tokio_tungstenite::tungstenite::Message::Text(text)) => {
                let event: Value = serde_json::from_str(&text).unwrap();
                assert_ne!(event["data"]["id"], id, "{event}");
            }
            Ok(_) => {}
            Err(_) => return,
        }
    }
}

#[test]
fn an_incompatible_machine_is_not_relayed_nor_its_list_kept() {
    let a = TestCore::start(&[]);
    let mut watch = try_connect(&a, "since=0", &[("Authorization", &a.bearer())]).unwrap();
    assert_eq!(next(&mut watch)["type"], "hello");
    connect_route(&a, "m1", Route::Incompatible);
    let state = next(&mut watch);
    assert_eq!(
        (
            state["type"].as_str(),
            state["data"]["compatible"].as_bool()
        ),
        (Some("machine.state"), Some(false))
    );
    expect_quiet(&mut watch, "m1", Duration::from_millis(1500));
    assert!(a.relay().runs().is_empty());
    assert_eq!(cache_of(&a, "m1"), None);
}

#[test]
fn a_remote_that_refuses_the_relay_takes_the_machine_offline() {
    let a = TestCore::start(&[]);
    let remote = common::remote::fake_remote(
        &a,
        Arc::new(|_, _| {
            common::remote::Answer::json(
                401,
                r#"{"error":{"code":"UNAUTHORIZED","message":"Sign in first."}}"#,
            )
        }),
    );
    connect_route(&a, "m1", route_to(remote.port, &remote.token));
    eventually(Duration::from_secs(5), "m1 offline", || {
        a.machines().get(&"m1".to_string()).unwrap().reason
            == Some(hub_core::machines::Reason::HubMissing)
    });
}
