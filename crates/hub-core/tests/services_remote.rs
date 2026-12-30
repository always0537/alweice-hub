#![cfg(feature = "test-hooks")]

//! The tools of the services one Hub is signed in to (PRD-72), for its sessions on other machines.
//! Hub A is signed in to a fake Jira and has the machine `b`, the core B in this process
//! (`connect_to`), which is signed in to nothing. The sessions of A run on B.

mod common;

use std::fs;
use std::time::Duration;

use common::live::{create_body, wait_until, work_text};
use common::machines::{browser, connect_to};
use common::messages::{Hub, code, hub, hub_with, id};
use common::quota::until;
use common::services::{
    Call, asked, give, hub_with_jira, questions, service_tools, set, tool_list,
};
use common::{JSON, Resp, Socket, TestCore, sha256, try_connect};
use hub_core::machines::Reason;
use hub_services::testing::{FakeService, Reply, Step};
use serde_json::{Value, json};

const SERVICES: &str = "x-alweice-services";
const TOOLS: [&str; 2] = ["jira_read", "jira_write"];
const AWAY: &str = "The Hub that started this session is not connected.";
const UNKNOWN: &str = "It is not known whether this was done. Check before trying again.";
const SAID_NO: &str = "The user said no.";

struct World {
    a: Hub,
    b: Hub,
    jira: FakeService,
}

fn world() -> World {
    world_with(|_| {})
}

/// `configure`: B's core.
fn world_with(configure: impl FnOnce(&mut TestCore)) -> World {
    let (a, jira) = hub_with_jira(|_| {});
    let b = hub_with(configure);
    connect_to(&a.c, "b", &b.c);
    let world = World { a, b, jira };
    world.wait_relays(1);
    world
}

impl World {
    /// Starts a session of A's on B.
    fn start(&self, text: &str) -> Value {
        let list = give(&self.b, &tool_list());
        let body = create_body(&self.b.agent, &work_text(&self.b.c), text);
        let path = "/api/machines/b/api/sessions";
        let r = with_token(&self.a.c, "POST", path, &body, Some(&list));
        assert_eq!(r.status, 201, "{}", r.body);
        r.json()
    }

    /// Waits until `n` relays are connected to B.
    fn wait_relays(&self, n: usize) {
        wait_until("the relays", || self.b.c.relays() == n);
    }

    fn disconnect(&self) {
        let (machines, b) = (self.a.c.machines(), "b".to_string());
        let gone = machines.disconnect(&b, Reason::Disconnected);
        self.a.c.rt.block_on(gone);
        self.wait_relays(0);
    }

    fn connect(&self) {
        connect_to(&self.a.c, "b", &self.b.c);
        self.wait_relays(1);
    }

    /// Answers a question of a session on B from A's page.
    fn answer(&self, session: &Value, request: &str, option: &str) {
        let path = format!(
            "/api/machines/b/api/sessions/{}/requests/{request}",
            id(session)
        );
        let body = json!({ "optionId": option }).to_string();
        let r = self.a.page("POST", &path, &body);
        assert_eq!(r.status, 204, "{}", r.body);
    }
}

fn done() -> Result<String, String> {
    Ok("done".to_string())
}

fn err(text: &str) -> Result<String, String> {
    Err(text.to_string())
}

fn with_token(c: &TestCore, method: &str, path: &str, body: &str, list: Option<&str>) -> Resp {
    let bearer = c.bearer();
    let mut headers = vec![("Authorization", bearer.as_str()), JSON];
    headers.extend(list.map(|list| (SERVICES, list)));
    c.req(method, path, &headers, Some(body))
}

fn log(c: &TestCore) -> String {
    fs::read_to_string(c.data_dir().join("logs/core.log")).unwrap_or_default()
}

/// A relay of `hub` that is only this test: it reads and does nothing.
fn relay(hub: &Hub) -> Socket {
    let auth = hub.c.bearer();
    let headers = [("Authorization", auth.as_str())];
    try_connect(&hub.c, "since=0&relay=1", &headers).unwrap_or_else(|e| panic!("{e:?}"))
}

/// The id of the next `hub.request` a relay is told.
fn request(relay: &mut Socket) -> String {
    let told = until(relay, |e| e["type"] == "hub.request");
    let id = &told.last().unwrap()["data"]["id"];
    id.as_str().unwrap().to_string()
}

// ---- the list ----

#[test]
fn taking_a_list() {
    let (a, b) = (hub(), hub());
    connect_to(&a.c, "b", &b.c);
    let list = tool_list();
    let list_path = |text: &str| format!("/api/service-tools/{}", sha256(text));
    let path = list_path(&list);
    let put = |path: &str, body: &str| with_token(&b.c, "PUT", path, body, None);
    let r = put(&path, &list);
    assert_eq!((r.status, r.body.as_str()), (204, ""));

    let bad = (400, "BAD_REQUEST".to_string());
    assert_eq!(code(&put(&path, &format!("{list} "))), bad);
    for other in [
        "",
        "[]",
        "{}",
        r#"{"services":[{}]}"#,
        r#"{"services":[{"tools":[]}]}"#,
    ] {
        assert_eq!(code(&put(&list_path(other), other)), bad, "{other}");
    }
    let long = format!("{list}{}", " ".repeat(1024 * 1024));
    let too_large = (413, "PAYLOAD_TOO_LARGE".to_string());
    assert_eq!(code(&put(&list_path(&long), &long)), too_large);

    let r = browser(&b.c, &b.cookie, "PUT", &path, Some(&list));
    assert_eq!(code(&r), (403, "TOKEN_REQUIRED".to_string()));
    let there = format!("/api/machines/b{path}");
    let not_forwarded = (404, "NOT_FORWARDED".to_string());
    let r = browser(&a.c, &a.cookie, "PUT", &there, Some(&list));
    assert_eq!(code(&r), not_forwarded);
    let r = with_token(&a.c, "PUT", &there, &list, None);
    assert_eq!(code(&r), not_forwarded);
}

#[test]
fn a_launch_with_a_list() {
    let b = hub();
    let number = give(&b, &tool_list());
    let given = |list: Option<&str>| service_tools(&b, &b.start_given(list).0);
    let none: [&str; 0] = [];
    assert_eq!(given(Some(&number)), TOOLS);
    for without in [None, Some("x"), Some(&*number.to_uppercase())] {
        assert_eq!(given(without), none);
    }
    assert!(!log(&b.c).contains("without the tools of the services"));
    let unknown = sha256("another list");
    assert_eq!(given(Some(&unknown)), none);
    let line = format!("starts without the tools of the services: the list {unknown}");
    assert_eq!(log(&b.c).matches(&line).count(), 1);
}

// ---- the calls ----

#[test]
fn a_session_there_uses_the_service_here() {
    let w = world();
    let x = w.start("");
    let answer = json!({"isError": true, "content": [
        {"type": "text", "text": "a picture"},
        {"type": "image", "data": "aGk=", "mimeType": "image/png"},
    ]});
    w.jira
        .answer_next(Step::Call, Reply::Result(answer.clone()));
    let args = json!({"key": "A-1", "nested": {"list": [1, null, "二"]}});
    let params = json!({"name": "jira_read", "arguments": args});
    assert_eq!(w.b.mcp(&x, "tools/call", params), answer);
    let calls = w.jira.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!((calls[0].tool.as_str(), &calls[0].args), ("read", &args));
}

#[test]
fn a_large_answer_comes_whole() {
    let w = world();
    let x = w.start("");
    let of = |text: &str| json!({"content": [{"type": "text", "text": text}], "isError": false});
    let left = 921_600 - of("").to_string().len();
    let text = format!("{}{}", "字".repeat(left / 3), "x".repeat(left % 3));
    let answer = of(&text);
    assert_eq!(answer.to_string().len(), 921_600);
    w.jira
        .answer_next(Step::Call, Reply::Result(answer.clone()));
    let params = json!({"name": "jira_read", "arguments": {}});
    let got = w.b.mcp(&x, "tools/call", params);
    assert!(got == answer, "{} bytes", got.to_string().len());
}

#[test]
fn when_the_owner_is_away() {
    let w = world_with(|c| c.request_wait = Some(Duration::from_secs(3)));
    let x = w.start("");
    let read = |session: &Value| w.b.tool(session, "jira_read", json!({}));
    w.disconnect();
    assert_eq!(read(&x), err(AWAY));
    let drafts = w.b.c.data_dir().join("drafts").join(id(&x));
    let file = drafts.join("a.html");
    fs::write(&file, "<h1>Hi</h1>").unwrap();
    let shown = w.b.tool(&x, "render_html", json!({ "path": file }));
    assert!(shown.is_ok(), "{shown:?}");

    // One that is not the owner.
    let mut other = relay(&w.b);
    w.wait_relays(1);
    assert_eq!(read(&x), err(AWAY));
    request(&mut other);

    let (y, launch) = w.b.start_given(Some(&give(&w.b, &tool_list())));
    let bearer = w.b.c.bearer();
    let headers = [
        ("Authorization", bearer.as_str()),
        ("X-Alweice-Launch", launch.as_str()),
    ];
    std::thread::scope(|scope| {
        let reading = scope.spawn(|| read(&y));
        let path = format!("/api/hub-requests/{}", request(&mut other));
        let r = w.b.c.req("GET", &path, &headers, None);
        assert_eq!(r.status, 200, "{}", r.body);
        let place = json!({"agent": w.b.agent, "kind": "claude",
            "project": r.json()["args"]["from"]["project"]});
        assert!(place["project"].is_string(), "{place}");
        let args = json!({"tool": "jira_read", "arguments": {}, "approved": null, "from": place});
        let whole = json!({"session": y["id"], "tool": "call_service", "args": args});
        assert_eq!(r.json(), whole);
        assert_eq!(reading.join().unwrap(), err(UNKNOWN));
    });
    assert!(w.jira.calls().is_empty());
}

#[test]
fn asked_there_and_done_here() {
    let w = world();
    set(&w.a, "write", "ask");
    let x = w.start("long");
    let mut seen = relay(&w.b);
    w.wait_relays(2);
    let call = Call::start(&w.b, &x, "jira_write");
    let question = asked(&w.b, &x, 1);
    let first = request(&mut seen);
    assert_eq!(questions(&w.b, &x)[0].1, "Jira: jira_write");

    // A relay is told first of the requests that are open as it connects.
    let mut late = relay(&w.b);
    w.wait_relays(3);
    w.b.tool(&x, "list_sessions", json!({})).unwrap();
    assert_ne!(request(&mut late), first);

    assert!(w.jira.calls().is_empty());
    w.answer(&x, &question, "allow");
    assert_eq!(call.outcome(), done());
    assert_eq!(w.jira.calls().len(), 1);
}

#[test]
fn allowed_for_that_session_only() {
    let w = world();
    set(&w.a, "write", "ask");
    let (x, y) = (w.start("long"), w.start("long"));
    let call = Call::start(&w.b, &x, "jira_write");
    w.answer(&x, &asked(&w.b, &x, 1), "allow_session");
    assert_eq!(call.outcome(), done());
    assert_eq!(Call::start(&w.b, &x, "jira_write").outcome(), done());
    assert_eq!(w.jira.calls().len(), 2);

    let call = Call::start(&w.b, &y, "jira_write");
    w.answer(&y, &asked(&w.b, &y, 1), "deny");
    assert_eq!(call.outcome(), err(SAID_NO));
    let own = w.a.start("long");
    let call = Call::start(&w.a, &own, "jira_write");
    let question = asked(&w.a, &own, 1);
    let body = json!({ "optionId": "deny" }).to_string();
    let r = w.a.post(&own, &format!("requests/{question}"), &body);
    assert_eq!(r.status, 204, "{}", r.body);
    assert_eq!(call.outcome(), err(SAID_NO));
    assert_eq!(w.jira.calls().len(), 2);
}

#[test]
fn said_again_is_done_once() {
    let w = world();
    let x = w.start("");
    let held = w.jira.hold(Step::Call);
    let call = Call::start(&w.b, &x, "jira_write");
    held.reached();
    w.disconnect();
    w.connect();
    // Said after the one that is open.
    w.b.tool(&x, "list_sessions", json!({})).unwrap();
    held.release();
    assert_eq!(call.outcome(), done());
    assert_eq!(w.jira.calls().len(), 1);
}
