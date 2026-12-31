#![cfg(feature = "testing")]

mod common;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::ws::{Message, WebSocketUpgrade};
use axum::extract::{RawQuery, State};
use axum::routing::get;
use common::live;
use common::machines::{connect_route, connect_to, eventually, route_to};
use common::quota::browser;
use common::{Socket, TestCore, next, try_connect};
use hub_machines::machines::Route;
use hub_machines::machines::relay::Cursor;
use serde_json::{Value, json};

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

#[derive(Clone, Copy, PartialEq)]
enum End {
    Open,
    /// Closing with what the relay said unread resets the connection, which may drop messages the
    /// relay has not read yet.
    Close,
}

type Script = Arc<dyn Fn(usize) -> (Vec<Value>, End) + Send + Sync>;

#[derive(Default)]
struct Noted {
    queries: Vec<String>,
    told: Vec<(usize, Value)>,
}

struct FakeEvents {
    port: u16,
    noted: Arc<Mutex<Noted>>,
}

impl FakeEvents {
    fn queries(&self) -> Vec<String> {
        self.noted.lock().unwrap().queries.clone()
    }

    fn told(&self) -> Vec<(usize, Value)> {
        self.noted.lock().unwrap().told.clone()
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
                move |State((noted, script)): State<(Arc<Mutex<Noted>>, Script)>,
                      RawQuery(query): RawQuery,
                      upgrade: WebSocketUpgrade| async move {
                    let n = {
                        let mut noted = noted.lock().unwrap();
                        noted.queries.push(query.unwrap_or_default());
                        noted.queries.len() - 1
                    };
                    let (messages, end) = script(n);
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
                        while let Some(Ok(message)) = socket.recv().await {
                            if let Message::Text(text) = message {
                                let said = serde_json::from_str(&text).unwrap();
                                noted.lock().unwrap().told.push((n, said));
                                if end == End::Close {
                                    let _ = socket.send(Message::Close(None)).await;
                                    return;
                                }
                            }
                        }
                    })
                },
            ),
        )
        .route(
            "/api/sessions",
            get(|| async { axum::Json(json!({"sessions": [], "seq": 0, "run": "R"})) }),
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
fn a_lost_event_socket_is_opened_again_from_where_it_was() {
    let a = common::start();
    let fake = fake_events(
        &a,
        Arc::new(|n| match n {
            0 => (
                vec![
                    hello("R1"),
                    remote_event(1, "session.text"),
                    remote_event(2, "session.text"),
                ],
                End::Close,
            ),
            _ => (
                vec![
                    hello("R2"),
                    json!({"machine": "local", "seq": 5, "type": "resync", "session": null,
                           "data": {}}),
                ],
                End::Open,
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
    assert_eq!(queries[0], "since=0&relay=1");
    assert_eq!(queries[1], "since=2&run=R1&relay=1");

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
        hub_machines::machines::MachineState::Connected
    );
    expect_quiet(&mut watch, "m1", Duration::from_millis(1500));
}

fn viewers(n: u64) -> Value {
    json!({"type": "viewers", "browsers": n})
}

#[test]
fn a_socket_opened_again_tells_the_viewers_again() {
    let a = live::core();
    let _browser = browser(&a);
    live::wait_until("a browser", || a.browsers() == 1);
    let fake = fake_events(
        &a,
        Arc::new(|n| {
            let end = if n == 0 { End::Close } else { End::Open };
            (vec![hello("R1")], end)
        }),
    );
    connect_route(&a, "m1", route_to(fake.port, "t"));
    eventually(Duration::from_secs(10), "told on both sockets", || {
        fake.told().len() >= 2
    });
    assert_eq!(fake.told()[..2], [(0, viewers(1)), (1, viewers(1))]);
}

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
    let a = common::start();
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
    let a = common::start();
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
            == Some(hub_machines::machines::Reason::HubMissing)
    });
}

fn open(c: &TestCore, query: &str) -> Socket {
    try_connect(c, query, &[("Authorization", &c.bearer())]).unwrap()
}

fn read_until(socket: &mut Socket, done: impl Fn(&Value) -> bool) -> Vec<Value> {
    let mut events = Vec::new();
    loop {
        let event = next(socket);
        let last = done(&event);
        events.push(event);
        if last {
            return events;
        }
    }
}

fn is_resync_of(e: &Value, id: &str) -> bool {
    e["type"] == "machine.resync" && e["data"]["id"] == id
}

#[test]
fn a_newer_socket_gets_connected_then_resync_then_the_remotes_events() {
    let a = common::start();
    let b = common::start();
    let mut socket = open(&a, "since=0&m=");
    let hello = next(&mut socket);
    assert_eq!(
        hello["data"],
        json!({"run": a.bus().run(), "seq": hello["data"]["seq"], "machines": {}})
    );
    connect_to(&a, "m1", &b);
    let before = read_until(&mut socket, |e| is_resync_of(e, "m1"));
    let seq = b
        .bus()
        .publish("session.text", Some("S1"), json!({"text": "hi"}));
    let after = read_until(&mut socket, |e| e["machine"] == "m1");
    let events: Vec<Value> = before.into_iter().chain(after).collect();
    let about: Vec<&Value> = events
        .iter()
        .filter(|e| e["data"]["id"] == "m1" || e["machine"] == "m1")
        .collect();
    assert_eq!(about.len(), 3, "{about:#?}");
    assert_eq!(about[0]["type"], "machine.state");
    assert_eq!(about[0]["data"]["state"], "connected");
    assert_eq!(
        about[1],
        &json!({"machine": "local", "seq": about[1]["seq"], "type": "machine.resync",
                "session": null, "data": {"id": "m1"}})
    );
    assert!(about[0]["seq"].as_u64() < about[1]["seq"].as_u64());
    assert_eq!(
        about[2],
        &json!({"machine": "m1", "seq": seq, "type": "session.text", "session": "S1",
                "data": {"text": "hi"}})
    );
}

/// While shut it accepts connections and closes them at once, as an ssh forward does when
/// nothing listens on the remote port.
struct Gate {
    port: u16,
    open: Arc<std::sync::atomic::AtomicBool>,
    cut: tokio::sync::watch::Sender<u64>,
}

impl Gate {
    fn shut(&self) {
        self.open.store(false, std::sync::atomic::Ordering::SeqCst);
        self.cut.send_modify(|n| *n += 1);
    }
}

fn gate(c: &TestCore, to: u16) -> Gate {
    let open = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let (cut, _) = tokio::sync::watch::channel(0u64);
    let (passing, cuts) = (open.clone(), cut.clone());
    let port = c.rt.block_on(async move {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                if !passing.load(std::sync::atomic::Ordering::SeqCst) {
                    continue;
                }
                let mut cut = cuts.subscribe();
                tokio::spawn(async move {
                    let Ok(mut core) = tokio::net::TcpStream::connect(("127.0.0.1", to)).await
                    else {
                        return;
                    };
                    tokio::select! {
                        _ = tokio::io::copy_bidirectional(&mut stream, &mut core) => {}
                        _ = cut.changed() => {}
                    }
                });
            }
        });
        port
    });
    Gate { port, open, cut }
}

fn connect_through(a: &TestCore, gate: &Gate, b: &TestCore) {
    connect_route(
        a,
        "m1",
        Route::Up {
            base: format!("http://127.0.0.1:{}", gate.port),
            host: format!("127.0.0.1:{}", b.port),
            token: b.token.clone(),
        },
    );
    eventually(Duration::from_secs(10), "m1 relayed", || {
        a.relay().runs().contains_key("m1")
    });
}

#[test]
fn a_remote_core_that_stops_answering_takes_the_machine_offline() {
    let a = common::start();
    let b = common::start();
    let gate = gate(&a, b.port);
    connect_through(&a, &gate, &b);
    let shut = Instant::now();
    gate.shut();
    let events = local_events(&a, |events| {
        of_machine(events, "machine.state", "m1")
            .iter()
            .any(|e| e["data"]["state"] == "offline")
    });
    let elapsed = shut.elapsed();
    let states = of_machine(&events, "machine.state", "m1");
    let last = states.last().unwrap();
    assert_eq!(last["data"]["reason"], "disconnected", "{last}");
    assert!(
        elapsed >= hub_machines::machines::relay::DOWN_FOR && elapsed < Duration::from_secs(15),
        "{elapsed:?}"
    );
    assert_eq!(a.machines().route(&"m1".to_string()), Route::Offline);
    eventually(Duration::from_secs(10), "m1 no longer relayed", || {
        !a.relay().runs().contains_key("m1")
    });
}
