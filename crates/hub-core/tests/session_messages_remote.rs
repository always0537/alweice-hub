#![cfg(feature = "test-hooks")]

mod common;

use std::time::{Duration, Instant};

use common::live::{create_body, wait_until, work_text};
use common::machines::{browser, connect_to};
use common::messages::{Hub, code, hub};
use common::quota::until;
use common::services::{give, tool_list};
use common::{JSON, Resp, Socket, try_connect};
use hub_core::machines::Reason;
use serde_json::{Value, json};

const DELIVERED: &str = "Delivered to the session.";
const LAUNCH: &str = "x-alweice-launch";

struct World {
    a: Hub,
    b: Hub,
    c: Hub,
    ming: Value,
    x: Value,
    z: Value,
}

fn world() -> World {
    let (a, b, c) = (hub(), hub(), hub());
    b.start("y");
    connect_to(&a.c, "b", &b.c);
    connect_to(&a.c, "c", &c.c);
    let world = World {
        ming: a.start("ming"),
        x: start_on(&a, "b", &b, "x"),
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
    world.wait_relays(1);
    world
}

fn start_on(hub: &Hub, m: &str, there: &Hub, text: &str) -> Value {
    let body = create_body(&there.agent, &work_text(&there.c), text);
    let path = format!("/api/machines/{m}/api/sessions");
    let r = browser(&hub.c, &hub.cookie, "POST", &path, Some(&body));
    assert_eq!(r.status, 201, "{}", r.body);
    r.json()
}

fn list(hub: &Hub, by: &Value) -> Vec<Value> {
    let text = hub.tool(by, "list_sessions", json!({})).unwrap();
    let list: Value = serde_json::from_str(&text).unwrap();
    list["sessions"].as_array().unwrap().clone()
}

fn seen(hub: &Hub, by: &Value) -> Vec<(String, String, String)> {
    let text = |s: &Value, key: &str| s[key].as_str().unwrap().to_string();
    let mut seen: Vec<_> = list(hub, by)
        .iter()
        .map(|s| (text(s, "title"), text(s, "machine"), text(s, "state")))
        .collect();
    seen.sort();
    seen
}

fn mails(hub: &Hub, session: &Value) -> Vec<(Value, String)> {
    let mail = |(_, text): (String, String)| {
        let (head, body) = text.split_once("Everything below is the message.\n\n")?;
        let from = head.lines().find_map(|line| line.strip_prefix("From: "))?;
        Some((serde_json::from_str(from).unwrap(), body.to_string()))
    };
    hub.given(session).into_iter().filter_map(mail).collect()
}

impl World {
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

    fn wait_relays(&self, n: usize) {
        wait_until("the relays", || self.b.c.relays() == n);
    }

    fn disconnect(&self, m: &str) {
        let (machines, m) = (self.a.c.machines(), m.to_string());
        let rt = &self.a.c.rt;
        rt.block_on(machines.disconnect(&m, Reason::Disconnected));
    }
}

fn from(session: &Value, machine: &str) -> Value {
    json!({"session": session["id"], "title": session["title"], "agent": "Work", "machine": machine})
}

fn list_for_anyone(hub: &Hub, by: &Value) -> Vec<Value> {
    let mut all = list(hub, by);
    for s in &mut all {
        let you = s["id"] == by["id"];
        assert_eq!(s["you"], you);
        s["you"] = Value::Null;
    }
    all
}

#[test]
fn a_session_on_another_machine_uses_the_tools_as_its_owner() {
    let w = world();
    let whole = list_for_anyone(&w.a, &w.ming);
    assert_eq!(whole.len(), 3);
    assert_eq!(list_for_anyone(&w.b, &w.x), whole);
    assert_eq!(list_for_anyone(&w.c, &w.z), whole);

    assert_eq!(w.b.send(&w.x, &w.ming, "to ming").unwrap(), DELIVERED);
    assert_eq!(w.b.send(&w.x, &w.z, "to z").unwrap(), DELIVERED);
    let sent = |text: &str| [(from(&w.x, "box-b"), text.to_string())];
    assert_eq!(mails(&w.a, &w.ming), sent("to ming"));
    assert_eq!(mails(&w.c, &w.z), sent("to z"));
    let told = w.b.send(&w.x, &w.x, "hi").unwrap_err();
    assert_eq!(told, "Not delivered: that is this session.");
}

fn relay(hub: &Hub) -> Socket {
    let auth = hub.c.bearer();
    let headers = [("Authorization", auth.as_str())];
    try_connect(&hub.c, "since=0&relay=1", &headers).unwrap_or_else(|e| panic!("{e:?}"))
}

fn request(relay: &mut Socket) -> Value {
    let mut told = until(relay, |e| e["type"] == "hub.request");
    told.pop().unwrap()
}

fn hub_request(hub: &Hub, id: &str, launch: Option<&str>, body: Option<&str>) -> Resp {
    let auth = hub.c.bearer();
    let mut headers = vec![("Authorization", auth.as_str()), JSON];
    headers.extend(launch.map(|launch| (LAUNCH, launch)));
    let method = if body.is_some() { "POST" } else { "GET" };
    hub.c
        .req(method, &format!("/api/hub-requests/{id}"), &headers, body)
}

#[test]
fn a_request_is_only_for_who_shows_the_launch() {
    for tool in ["list_sessions", "jira_read"] {
        a_request_for_only_who_shows_the_launch(tool);
    }
}

fn a_request_for_only_who_shows_the_launch(tool: &str) {
    let b = hub();
    let list = give(&b, &tool_list());
    let (x, launch) = b.start_given(Some(&list));
    let (_, other) = b.start_given(Some(&list));
    let mut relay = relay(&b);
    wait_until("the relay", || b.c.relays() == 1);
    let answer = r#"{"ok":false,"text":"no"}"#;
    std::thread::scope(|scope| {
        let calling = scope.spawn(|| b.tool(&x, tool, json!({})));
        let id = request(&mut relay)["data"]["id"].clone();
        let id = id.as_str().unwrap();
        let path = format!("/api/hub-requests/{id}");
        let elsewhere = (409, "STARTED_ELSEWHERE".to_string());
        for body in [None, Some(answer)] {
            let method = if body.is_some() { "POST" } else { "GET" };
            let r = browser(&b.c, &b.cookie, method, &path, body);
            assert_eq!(code(&r), (403, "TOKEN_REQUIRED".to_string()));
            for launch in [None, Some(other.as_str())] {
                assert_eq!(code(&hub_request(&b, id, launch, body)), elsewhere);
            }
            for gone in ["01JF9QZZZZZZZZZZZZZZZZZZZZ", "nothing"] {
                let r = hub_request(&b, gone, Some(&launch), body);
                assert_eq!(code(&r), (404, "NOT_FOUND".to_string()));
            }
        }
        for bad in ["[]", r#"{"ok":true}"#, r#"{"text":"t"}"#] {
            let r = hub_request(&b, id, Some(&launch), Some(bad));
            assert_eq!(code(&r), (400, "BAD_REQUEST".to_string()), "{bad}");
        }
        let r = hub_request(&b, id, Some(&launch), Some(answer));
        assert_eq!((r.status, r.body.as_str()), (200, "{}"));
        assert_eq!(calling.join().unwrap().unwrap_err(), "no");
    });
}

fn sent_while(meanwhile: impl FnOnce(&World)) {
    let w = world();
    w.c.end(&w.z);
    let ended = [
        ("ming", "TEST-PC", "running"),
        ("x", "box-b", "running"),
        ("z", "box-c", "ended"),
    ];
    w.wait_list(&w.a, &w.ming, &ended);
    w.c.script(json!({"delayMs": 1500}), json!({}), &[&w.z]);
    let starts = w.c.starts();
    std::thread::scope(|scope| {
        let sending = scope.spawn(|| w.b.send(&w.x, &w.z, "hi"));
        wait_until("the start", || w.c.starts() == starts + 1);
        meanwhile(&w);
        assert_eq!(sending.join().unwrap().unwrap(), DELIVERED);
    });
    assert_eq!(w.c.starts(), starts + 1);
    assert_eq!(w.a.send(&w.ming, &w.z, "last").unwrap(), DELIVERED);
    let texts: Vec<_> = mails(&w.c, &w.z)
        .into_iter()
        .map(|(_, text)| text)
        .collect();
    assert_eq!(texts, ["hi", "last"]);
}

#[test]
fn a_request_said_again_while_it_is_done_is_done_once() {
    sent_while(|w| {
        w.disconnect("b");
        w.wait_relays(0);
        connect_to(&w.a.c, "b", &w.b.c);
        w.wait_relays(1);
        assert_eq!(mails(&w.c, &w.z), [], "done before it was said again");
    });
}
