//! Messages between sessions on different machines (PRD-57). Hub A has the machines `b` and `c`,
//! which are the cores B and C in this process (`connect_to`); D has `b` too. `ming` runs on A,
//! `x` on B and `z` on C, all started by A; `y` runs on B and is B's own.

#![cfg(feature = "test-hooks")]

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::live::{create_body, wait_until, work_text};
use common::machines::{browser, connect_route, connect_to, route_to};
use common::messages::{Hub, hub, hub_with, id};
use common::remote::{Answer, FakeRemote, Seen, fake_remote, fake_remote_holding};
use hub_core::machines::{Reason, Route};
use serde_json::{Value, json};

const OFFLINE: &str = "Not delivered: the session's machine is offline.";
const DELIVERED: &str = "Delivered to the session.";
const UNKNOWN: &str =
    "It is not known whether the message was delivered. Do not send it again without checking.";
const LAUNCH: &str = "x-alweice-launch";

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

// ---- to another machine ----

/// Who a mail of `session`, which runs on the machine called `machine`, is from.
fn from(session: &Value, machine: &str) -> Value {
    json!({"session": session["id"], "title": session["title"], "agent": "Work", "machine": machine})
}

#[test]
fn a_message_reaches_a_session_on_another_machine_once() {
    let w = world();
    assert_eq!(w.a.send(&w.ming, &w.x, "hi\nthere").unwrap(), DELIVERED);
    assert_eq!(
        mails(&w.b, &w.x),
        [(from(&w.ming, "TEST-PC"), "hi\nthere".to_string())]
    );
}

#[test]
fn an_ended_session_on_another_machine_is_started_and_is_ours_then() {
    let w = world();
    w.b.end(&w.x);
    w.b.end(&w.y);
    let ended = [
        ("ming", "TEST-PC", "running"),
        ("x", "box-b", "ended"),
        ("y", "box-b", "ended"),
        ("z", "box-c", "running"),
    ];
    w.wait_list(&w.a, &w.ming, &ended);
    w.b.script(json!({}), json!({}), &[&w.x, &w.y]);
    for to in [&w.x, &w.y] {
        assert_eq!(w.a.send(&w.ming, to, "hi").unwrap(), DELIVERED);
        assert_eq!(mails(&w.b, to).len(), 1);
        let path = format!("/api/machines/b/api/sessions/{}/prompts", id(to));
        let body = Some(r#"{"text":"from the page"}"#);
        let r = browser(&w.a.c, &w.a.cookie, "POST", &path, body);
        assert_eq!(r.status, 202, "{}", r.body);
    }
}

#[test]
fn a_session_another_hub_runs_gets_nothing() {
    let w = world();
    let no_such = "Not delivered: no such session in list_sessions.";
    assert_eq!(w.a.send(&w.ming, &w.y, "hi").unwrap_err(), no_such);
    assert_eq!(mails(&w.b, &w.y), []);
}

#[test]
fn a_start_that_fails_on_another_machine_loses_the_message() {
    let w = world();
    w.b.end(&w.x);
    let ended = [
        ("ming", "TEST-PC", "running"),
        ("x", "box-b", "ended"),
        ("z", "box-c", "running"),
    ];
    w.wait_list(&w.a, &w.ming, &ended);
    let error = json!({"error": {"kind": "protocol", "message": "boom"}});
    w.b.script(error, json!({}), &[&w.x]);
    assert_eq!(
        w.a.send(&w.ming, &w.x, "hi").unwrap_err(),
        "Not delivered: Unexpected reply from the CLI: boom"
    );
    w.b.script(json!({}), json!({}), &[&w.x]);
    assert_eq!(w.b.post(&w.x, "resume", "{}").status, 200);
    let prompt = r#"{"text":"next"}"#;
    assert_eq!(w.b.post(&w.x, "prompts", prompt).status, 202);
    // Whatever was kept would come before this one.
    assert_eq!(w.b.given(&w.x).last().unwrap().1, "next");
    assert_eq!(mails(&w.b, &w.x), []);
}

/// The one session of the fake machine, `S1`: ended, so anyone's.
const FAKE_LIST: &str = r#"{"sessions":[{"id":"S1","title":"s1","agentName":"Fake","cwd":"/srv",
    "updatedAt":1,"state":"ended","owner":null}],"seq":0,"run":"r"}"#;

const MAIL: &str = "/api/sessions/S1/mail";
const TAKE_OVER: &str = "/api/sessions/S1/take-over";

/// A Hub whose machine `b` is a fake one that answers a mail with `mail`, given how many came
/// before, once the test lets it go when `held`; and a session of the Hub.
fn with_fake(
    a: Hub,
    held: bool,
    mail: impl Fn(usize) -> Answer + Send + Sync + 'static,
) -> (Hub, FakeRemote, Value) {
    let respond = Arc::new(move |seen: &Seen, before: usize| match seen.path.as_str() {
        "/api/sessions" => Answer::json(200, FAKE_LIST),
        MAIL => mail(before),
        _ => Answer::json(200, r#"{"id":"S1"}"#),
    });
    let fake = if held {
        fake_remote_holding(
            &a.c,
            |seen| [MAIL, TAKE_OVER].contains(&&*seen.path),
            respond,
        )
    } else {
        fake_remote(&a.c, respond)
    };
    connect_route(&a.c, "b", route_to(fake.port, &fake.token));
    let ming = a.start("ming");
    wait_until("the fake's session", || seen(&a, &ming).len() == 2);
    (a, fake, ming)
}

fn s1() -> Value {
    json!({"id": "S1"})
}

#[test]
fn the_other_hubs_refusal_is_told_and_its_launch_kept() {
    let (a, fake, ming) = with_fake(hub(), false, |before| {
        let mut answer = match before {
            0 => Answer::json(
                409,
                r#"{"error":{"code":"STARTED_ELSEWHERE","message":"Another Hub's."}}"#,
            ),
            1 => Answer::json(500, "not ours"),
            _ => Answer::json(200, "{}"),
        };
        answer.headers.push((LAUNCH, format!("S1:n{before}")));
        answer
    });
    // The list still says it can be sent to.
    let told = a.send(&ming, &s1(), "hi").unwrap_err();
    assert_eq!(told, "Not delivered: Another Hub's.");
    let told = a.send(&ming, &s1(), "hi").unwrap_err();
    let answered = "Not delivered: the session's machine answered 500 Internal Server Error.";
    assert_eq!(told, answered);
    assert_eq!(a.send(&ming, &s1(), "hi").unwrap(), DELIVERED);

    let sent = fake.seen_at(MAIL);
    let shown: Vec<_> = sent.iter().map(|seen| seen.header(LAUNCH)).collect();
    assert_eq!(shown, [None, Some("n0"), Some("n1")]);
    let bodies: Vec<Value> = sent
        .iter()
        .map(|seen| serde_json::from_str(&seen.body).unwrap())
        .collect();
    assert_ne!(bodies[0]["id"], bodies[1]["id"]);
    let whole = json!({"id": bodies[0]["id"], "from": from(&ming, "TEST-PC"), "text": "hi"});
    assert_eq!(bodies[0], whole);
}

#[test]
fn what_became_of_a_message_may_not_be_known() {
    let (a, fake, ming) = with_fake(hub(), false, |_| Answer::cut_off());
    assert_eq!(a.send(&ming, &s1(), "hi").unwrap_err(), UNKNOWN);
    assert_eq!(fake.seen_at(MAIL).len(), 1);

    // Nothing listens there: it surely got nothing.
    let nowhere = route_to(common::machines::free_port(), "token");
    connect_route(&a.c, "b", nowhere);
    assert_eq!(a.send(&ming, &s1(), "hi").unwrap_err(), OFFLINE);

    let quick = hub_with(|c| c.mail_wait = Some(Duration::from_millis(300)));
    let (a, fake, ming) = with_fake(quick, true, |_| Answer::json(200, "{}"));
    assert_eq!(a.send(&ming, &s1(), "hi").unwrap_err(), UNKNOWN);
    assert_eq!(fake.seen_at(MAIL).len(), 1);
}

#[test]
fn a_message_and_a_take_over_of_one_session_go_out_one_at_a_time() {
    let (a, fake, ming) = with_fake(hub(), true, |_| {
        let mut answer = Answer::json(200, "{}");
        answer.headers.push((LAUNCH, "S1:of-the-mail".to_string()));
        answer
    });
    let path = format!("/api/machines/b{TAKE_OVER}");
    std::thread::scope(|scope| {
        let sending = scope.spawn(|| a.send(&ming, &s1(), "hi"));
        wait_until("the mail", || fake.seen_at(MAIL).len() == 1);
        let taking = scope.spawn(|| browser(&a.c, &a.cookie, "POST", &path, Some("{}")));
        // A request that must not come can only be waited for. Too short a wait misses a fault,
        // and never fails without one.
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(fake.seen_at(TAKE_OVER).len(), 0);
        fake.let_one_go();
        wait_until("the take-over", || fake.seen_at(TAKE_OVER).len() == 1);
        fake.let_one_go();
        assert_eq!(sending.join().unwrap().unwrap(), DELIVERED);
        assert_eq!(taking.join().unwrap().status, 200);
    });
    let shown = fake.seen_at(TAKE_OVER);
    assert_eq!(shown[0].header(LAUNCH), Some("of-the-mail"));
}
