//! Messages between sessions on different machines (PRD-57). Hub A has the machines `b` and `c`,
//! which are the cores B and C in this process (`connect_to`); D has `b` too. `ming` runs on A,
//! `x` on B and `z` on C, all started by A; `y` runs on B and is B's own.

#![cfg(feature = "test-hooks")]

mod common;

use std::time::{Duration, Instant};

use common::live::{create_body, wait_until, work_text};
use common::machines::{browser, connect_route, connect_to};
use common::messages::{Hub, hub};
use hub_core::machines::{Reason, Route};
use serde_json::{Value, json};

const OFFLINE: &str = "Not delivered: the session's machine is offline.";

struct World {
    a: Hub,
    b: Hub,
    c: Hub,
    ming: Value,
    x: Value,
    y: Value,
    z: Value,
}

/// Each session is titled as it is called here.
fn world() -> World {
    let (a, b, c) = (hub(), hub(), hub());
    connect_to(&a.c, "b", &b.c);
    connect_to(&a.c, "c", &c.c);
    let world = World {
        ming: a.start("ming"),
        x: start_on(&a, "b", &b, "x"),
        y: b.start("y"),
        z: start_on(&a, "c", &c, "z"),
        a,
        b,
        c,
    };
    world.wait_list(
        &world.a,
        &world.ming,
        &[
            ("ming", "TEST-PC", "running"),
            ("x", "box-b", "running"),
            ("z", "box-c", "running"),
        ],
    );
    world
}

/// Asks `there`, `hub`'s machine `m`, for a session through `hub`'s page.
fn start_on(hub: &Hub, m: &str, there: &Hub, text: &str) -> Value {
    let body = create_body(&there.agent, &work_text(&there.c), text);
    let path = format!("/api/machines/{m}/api/sessions");
    let r = browser(&hub.c, &hub.cookie, "POST", &path, Some(&body));
    assert_eq!(r.status, 201, "{}", r.body);
    r.json()
}

/// `list_sessions` as the session's agent, which runs on `hub`, gets it.
fn list(hub: &Hub, by: &Value) -> Vec<Value> {
    let text = hub.tool(by, "list_sessions", json!({})).unwrap();
    let list: Value = serde_json::from_str(&text).unwrap();
    list["sessions"].as_array().unwrap().clone()
}

/// The title, machine and state of each session listed, by title.
fn seen(hub: &Hub, by: &Value) -> Vec<(String, String, String)> {
    let text = |s: &Value, key: &str| s[key].as_str().unwrap().to_string();
    let mut seen: Vec<_> = list(hub, by)
        .iter()
        .map(|s| (text(s, "title"), text(s, "machine"), text(s, "state")))
        .collect();
    seen.sort();
    seen
}

/// The mails the session's agent on `hub` was given: who sent each, and its text.
fn mails(hub: &Hub, session: &Value) -> Vec<(Value, String)> {
    let mail = |(_, text): (String, String)| {
        let (head, body) = text.split_once("Everything below is the message.\n\n")?;
        let from = head.lines().find_map(|line| line.strip_prefix("From: "))?;
        Some((serde_json::from_str(from).unwrap(), body.to_string()))
    };
    hub.given(session).into_iter().filter_map(mail).collect()
}

impl World {
    /// Waits until the list has these: a machine's own list is read at most every 2 seconds.
    fn wait_list(&self, hub: &Hub, by: &Value, expected: &[(&str, &str, &str)]) {
        let owned = |(title, machine, state): &(&str, &str, &str)| {
            (title.to_string(), machine.to_string(), state.to_string())
        };
        let mut expected: Vec<_> = expected.iter().map(owned).collect();
        expected.sort();
        let mut last = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(20);
        while last != expected {
            assert!(Instant::now() < deadline, "{last:?}");
            std::thread::sleep(Duration::from_millis(50));
            last = seen(hub, by);
        }
    }

    fn disconnect(&self, m: &str) {
        let (machines, m) = (self.a.c.machines(), m.to_string());
        let rt = &self.a.c.rt;
        rt.block_on(machines.disconnect(&m, Reason::Disconnected));
    }
}

// ---- the list ----

#[test]
fn the_list_has_every_session_that_can_be_sent_to() {
    let w = world();
    let old = w.a.start("old");
    w.a.end(&old);
    // Changed last, on another machine: it comes first.
    w.b.c.clock.advance(60);
    let done = w.b.start("done");
    w.b.end(&done);
    w.c.end(&w.z);
    let expected = [
        ("ming", "TEST-PC", "running"),
        ("old", "TEST-PC", "ended"),
        ("x", "box-b", "running"),
        ("done", "box-b", "ended"),
        ("z", "box-c", "ended"),
    ];
    w.wait_list(&w.a, &w.ming, &expected);

    let all = list(&w.a, &w.ming);
    assert_eq!(all[0]["title"], "done");
    let x = all.iter().find(|s| s["title"] == "x").unwrap();
    let entry = json!({"id": w.x["id"], "title": "x", "agent": "Work", "machine": "box-b",
        "folder": w.x["cwd"], "state": "running", "you": false});
    assert_eq!(x, &entry);
    let you: Vec<_> = all.iter().filter(|s| s["you"] == true).collect();
    assert_eq!(you.len(), 1);
    assert_eq!(you[0]["id"], w.ming["id"]);

    // Another Hub's own shows once it has ended.
    w.b.end(&w.y);
    let mut expected = expected.to_vec();
    expected.push(("y", "box-b", "ended"));
    w.wait_list(&w.a, &w.ming, &expected);
}

#[test]
fn a_machine_out_of_reach_keeps_its_sessions_listed_but_takes_no_message() {
    let w = world();
    let done = w.c.start("done");
    w.c.end(&done);
    let with_c = |state: &'static str, ended: &'static str| {
        [
            ("ming", "TEST-PC", "running"),
            ("x", "box-b", "running"),
            ("z", "box-c", state),
            ("done", "box-c", ended),
        ]
    };
    w.wait_list(&w.a, &w.ming, &with_c("running", "ended"));

    w.disconnect("c");
    let refused = || {
        w.wait_list(&w.a, &w.ming, &with_c("offline", "offline"));
        for to in [&w.z, &done] {
            assert_eq!(w.a.send(&w.ming, to, "hi").unwrap_err(), OFFLINE);
        }
    };
    refused();
    connect_route(&w.a.c, "c", Route::Incompatible);
    refused();

    let starts = w.c.starts();
    connect_to(&w.a.c, "c", &w.c.c);
    w.wait_list(&w.a, &w.ming, &with_c("running", "ended"));
    wait_until("the relay", || w.c.c.relays() == 1);
    assert_eq!(mails(&w.c, &w.z), []);
    assert_eq!(w.c.starts(), starts);
}
