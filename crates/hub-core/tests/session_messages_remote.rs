//! Messages between sessions on different machines (PRD-57). Hub A has the machines `b` and `c`,
//! which are the cores B and C in this process (`connect_to`); D has `b` too. `ming` runs on A,
//! `x` on B and `z` on C, all started by A; `y` runs on B and is B's own.

#![cfg(feature = "test-hooks")]

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::live;
use common::live::{create_body, wait_until, work_text};
use common::machines::{browser, connect_route, connect_to, route_to};
use common::messages::{Hub, code, hub, hub_with, id};
use common::quota::until;
use common::remote::{Answer, FakeRemote, Seen, fake_remote, fake_remote_holding};
use common::services::{give, tool_list};
use common::{JSON, Resp, Socket, TestCore, origin, sha256, try_connect};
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
    world_with(|_| {})
}

/// `configure`: B's core.
fn world_with(configure: impl FnOnce(&mut TestCore)) -> World {
    let (a, b, c) = (hub(), hub_with(configure), hub());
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
    world.wait_relays(1);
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

    /// Waits until `n` relays are connected to B.
    fn wait_relays(&self, n: usize) {
        wait_until("the relays", || self.b.c.relays() == n);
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

    let quick = hub_with(|c| c.mail_wait = Some(Duration::from_secs(3)));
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

// ---- asked for on another machine ----

const AWAY: &str = "The Hub that started this session is not connected.";
const SEND_AWAY: &str = "Not delivered: the Hub that started this session is not connected.";
const NO_ANSWER: &str = "The Hub that started this session did not answer.";

/// The list as `by` on `hub` gets it, without which one is asking.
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
    // A refusal is an error there too.
    let told = w.b.send(&w.x, &w.x, "hi").unwrap_err();
    assert_eq!(told, "Not delivered: that is this session.");
}

#[test]
fn a_session_of_the_machines_own_sees_only_that_machine() {
    let w = world();
    let own = (
        "y".to_string(),
        "TEST-PC".to_string(),
        "running".to_string(),
    );
    assert_eq!(seen(&w.b, &w.y), [own]);
}

/// A relay of `hub` that is only this test: it reads and does nothing.
fn relay(hub: &Hub) -> Socket {
    let auth = hub.c.bearer();
    let headers = [("Authorization", auth.as_str())];
    try_connect(&hub.c, "since=0&relay=1", &headers).unwrap_or_else(|e| panic!("{e:?}"))
}

/// The next `hub.request` a relay is told, whole.
fn request(relay: &mut Socket) -> Value {
    let mut told = until(relay, |e| e["type"] == "hub.request");
    told.pop().unwrap()
}

/// A browser of `hub` that follows its machines too.
fn page(hub: &Hub) -> Socket {
    let origin = origin(&hub.c);
    let headers = [("Cookie", hub.cookie.as_str()), ("Origin", origin.as_str())];
    try_connect(&hub.c, "since=0&m=", &headers).unwrap_or_else(|e| panic!("{e:?}"))
}

#[test]
fn only_the_owner_gets_to_know_what_is_asked() {
    let w = world();
    let d = hub();
    connect_to(&d.c, "b", &w.b.c);
    w.wait_relays(2);
    let mut spy = relay(&w.b);
    w.wait_relays(3);
    let mut pages = [page(&w.a), page(&w.b)];

    assert_eq!(w.b.send(&w.x, &w.ming, "a secret").unwrap(), DELIVERED);
    assert_eq!(mails(&w.a, &w.ming).len(), 1);
    let told = request(&mut spy);
    let x = live::list(&w.b.c)
        .into_iter()
        .find(|s| s["id"] == w.x["id"]);
    let id = told["data"]["id"].as_str().unwrap();
    let whole = json!({"type": "hub.request", "data": {"id": id, "owner": x.unwrap()["owner"]}});
    assert_eq!(told, whole);

    // After it on B's socket to A, and on both pages.
    w.b.c.sessions().publish("mark", None, json!({}));
    for page in &mut pages {
        let told = until(page, |e| e["type"] == "mark");
        assert!(told.iter().all(|e| e["type"] != "hub.request"), "{told:?}");
    }
}

#[test]
fn without_a_relay_the_owner_is_not_connected() {
    let w = world();
    w.disconnect("b");
    w.wait_relays(0);
    let asked = Instant::now();
    assert_eq!(
        w.b.tool(&w.x, "list_sessions", json!({})).unwrap_err(),
        AWAY
    );
    assert_eq!(w.b.send(&w.x, &w.ming, "hi").unwrap_err(), SEND_AWAY);
    assert!(asked.elapsed() < Duration::from_secs(10));
}

fn soon(c: &mut TestCore) {
    c.request_wait = Some(Duration::from_secs(3));
}

#[test]
fn a_request_nobody_fetches_was_surely_not_done() {
    let w = world_with(soon);
    let d = hub();
    connect_to(&d.c, "b", &w.b.c);
    w.wait_relays(2);
    w.disconnect("b");
    w.wait_relays(1);
    assert_eq!(w.b.send(&w.x, &w.ming, "hi").unwrap_err(), SEND_AWAY);
    let told = w.b.tool(&w.x, "list_sessions", json!({})).unwrap_err();
    assert_eq!(told, NO_ANSWER);
    assert_eq!(mails(&w.a, &w.ming), []);
}

/// `/api/hub-requests/<id>` of `hub` with the token and `launch`.
fn hub_request(hub: &Hub, id: &str, launch: Option<&str>, body: Option<&str>) -> Resp {
    let auth = hub.c.bearer();
    let mut headers = vec![("Authorization", auth.as_str()), JSON];
    headers.extend(launch.map(|launch| (LAUNCH, launch)));
    let method = if body.is_some() { "POST" } else { "GET" };
    hub.c
        .req(method, &format!("/api/hub-requests/{id}"), &headers, body)
}

#[test]
fn a_request_fetched_but_not_answered_may_have_been_done() {
    let b = hub_with(soon);
    let (x, launch) = b.start_launched();
    let mut relay = relay(&b);
    wait_until("the relay", || b.c.relays() == 1);
    let ming = json!({"id": "01MB"});
    let mut unanswered = |tool: &str, args: Value| {
        std::thread::scope(|scope| {
            let calling = scope.spawn(|| b.tool(&x, tool, args.clone()));
            let told = request(&mut relay);
            assert_eq!(told["data"]["owner"], sha256(&launch));
            let id = told["data"]["id"].as_str().unwrap().to_string();
            let r = hub_request(&b, &id, Some(&launch), None);
            assert_eq!(r.status, 200, "{}", r.body);
            let whole = json!({"session": x["id"], "tool": tool, "args": args});
            assert_eq!(r.json(), whole);
            let told = calling.join().unwrap().unwrap_err();
            let late = hub_request(&b, &id, Some(&launch), Some(r#"{"ok":true,"text":"t"}"#));
            assert_eq!(code(&late), (404, "NOT_FOUND".to_string()));
            told
        })
    };
    let args = json!({"session": ming["id"], "text": "hi"});
    assert_eq!(unanswered("send_message", args), UNKNOWN);
    assert_eq!(unanswered("list_sessions", json!({})), NO_ANSWER);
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

#[test]
fn a_request_is_not_passed_on_to_a_machine() {
    let w = world();
    let path = "/api/machines/b/api/hub-requests/01JF9QZZZZZZZZZZZZZZZZZZZZ";
    for (method, body) in [("GET", None), ("POST", Some("{}"))] {
        let r = browser(&w.a.c, &w.a.cookie, method, path, body);
        assert_eq!(code(&r), (404, "NOT_FORWARDED".to_string()));
    }
}

#[test]
fn a_request_open_when_the_owner_comes_back_is_said_again() {
    let w = world();
    let mut spy = relay(&w.b);
    w.wait_relays(2);
    w.disconnect("b");
    w.wait_relays(1);
    std::thread::scope(|scope| {
        let sending = scope.spawn(|| w.b.send(&w.x, &w.ming, "hi"));
        request(&mut spy);
        connect_to(&w.a.c, "b", &w.b.c);
        assert_eq!(sending.join().unwrap().unwrap(), DELIVERED);
    });
    assert_eq!(mails(&w.a, &w.ming).len(), 1);
}

/// X sends to Z, which has ended and takes a while to start; `meanwhile` runs once Z starts.
/// Whatever happens to B's relay then, X must learn it was delivered, and Z get it once.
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
    // Messages to one session wait for each other: a second "hi" would come before this.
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

#[test]
fn an_answer_lost_with_the_relay_is_handed_in_later() {
    sent_while(|w| {
        w.disconnect("b");
        w.wait_relays(0);
        wait_until("the message", || mails(&w.c, &w.z).len() == 1);
        // Nothing outside A shows that it tried to answer. Too short a wait only makes the test
        // weaker: it passes either way.
        std::thread::sleep(Duration::from_millis(500));
        connect_to(&w.a.c, "b", &w.b.c);
    });
}

#[test]
fn the_tools_go_with_the_session_to_who_takes_it_over() {
    let w = world();
    let d = hub();
    connect_to(&d.c, "b", &w.b.c);
    w.wait_relays(2);
    let path = format!("/api/machines/b/api/sessions/{}/take-over", id(&w.x));
    let r = browser(&d.c, &d.cookie, "POST", &path, Some("{}"));
    assert_eq!(r.status, 200, "{}", r.body);
    let own = d.start("own");
    let ds = [("own", "TEST-PC", "running"), ("x", "box-b", "running")];
    w.wait_list(&d, &own, &ds);
    assert_eq!(list_for_anyone(&w.b, &w.x), list_for_anyone(&d, &own));
    let without_x = [("ming", "TEST-PC", "running"), ("z", "box-c", "running")];
    w.wait_list(&w.a, &w.ming, &without_x);
}

#[test]
fn a_session_its_machine_took_back_meanwhile_is_no_longer_ours() {
    let w = world();
    w.disconnect("b");
    w.wait_relays(0);
    assert_eq!(w.b.post(&w.x, "take-over", "{}").status, 200);
    connect_to(&w.a.c, "b", &w.b.c);
    w.wait_relays(1);
    let own = [("x", "TEST-PC", "running"), ("y", "TEST-PC", "running")];
    w.wait_list(&w.b, &w.x, &own);
    let without_x = [("ming", "TEST-PC", "running"), ("z", "box-c", "running")];
    w.wait_list(&w.a, &w.ming, &without_x);
}

#[test]
fn a_long_list_comes_whole() {
    let w = world();
    let folder = "a folder with a long name/".repeat(8);
    let many: Vec<Value> = (0..500)
        .map(|n| {
            json!({"id": format!("S{n:03}"), "title": "t", "agentName": "Fake", "cwd": folder,
                "updatedAt": 1, "owner": null})
        })
        .collect();
    let many = json!({ "sessions": many }).to_string();
    assert!(many.len() > 100 * 1024);
    let fake = fake_remote(&w.a.c, Arc::new(move |_, _| Answer::json(200, &many)));
    connect_route(&w.a.c, "many", route_to(fake.port, &fake.token));
    wait_until("the long list", || list(&w.a, &w.ming).len() == 503);
    assert_eq!(list_for_anyone(&w.b, &w.x), list_for_anyone(&w.a, &w.ming));
}
