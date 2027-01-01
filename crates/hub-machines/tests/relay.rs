#![cfg(feature = "testing")]

mod common;

use common::machines::connect_to;
use common::{Socket, TestCore, next, try_connect};
use serde_json::{Value, json};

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
