#![cfg(feature = "test-hooks")]

//! The tools of the services one Hub is signed in to (PRD-72), for its sessions on other machines.
//! Hub A is signed in to a fake Jira and has the machine `b`, the core B in this process
//! (`connect_to`), which is signed in to nothing. The sessions of A run on B.

mod common;

use std::fs;
use std::sync::Arc;
use std::time::Duration;

use common::live::{create_body, log_path, wait_until, work_text};
use common::machines::{browser, connect_route, connect_to, route_to};
use common::messages::{Hub, code, hub, hub_with, id};
use common::quota::until;
use common::remote::{Answer, FakeRemote, Seen, fake_remote};
use common::services::{
    Call, asked, give, hub_with_jira, other_claude, questions, repo, service_tools, set, switch,
    tool_list,
};
use common::{JSON, Resp, Socket, TestCore, files_under, origin, sha256, try_connect};
use hub_core::machines::Reason;
use hub_services::testing::{FakeService, Reply, Step, state_of};
use serde_json::{Value, json};

const SERVICES: &str = "x-alweice-services";
const NONE: [&str; 0] = [];
const TOOLS: [&str; 2] = ["jira_read", "jira_write"];
const AWAY: &str = "The Hub that started this session is not connected.";
const UNKNOWN: &str = "It is not known whether this was done. Check before trying again.";
const SAID_NO: &str = "The user said no.";
const TURNED_OFF: &str = "The user turned this tool off in Alweice Hub.";
const NOT_CONNECTED: &str =
    "Jira is not connected. Ask the user to connect it in Alweice Hub, Settings, Services.";
const OFF_HERE: &str = "The user turned Jira off for this session in Alweice Hub.";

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
        self.start_in(&self.b.agent, &work_text(&self.b.c), text)
    }

    /// The same with another agent of B's, or in another folder there.
    fn start_in(&self, agent: &str, cwd: &str, text: &str) -> Value {
        let body = create_body(agent, cwd, text);
        let r = self.a.page("POST", "/api/machines/b/api/sessions", &body);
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
    assert_eq!(given(Some(&number)), TOOLS);
    for without in [None, Some("x"), Some(&*number.to_uppercase())] {
        assert_eq!(given(without), NONE);
    }
    assert!(!log(&b.c).contains("without the tools of the services"));
    let unknown = sha256("another list");
    assert_eq!(given(Some(&unknown)), NONE);
    let line = format!("starts without the tools of the services: the list {unknown}");
    assert_eq!(log(&b.c).matches(&line).count(), 1);
}

// ---- giving the list ----

#[test]
fn every_start_there_gets_the_tools() {
    let w = world();
    let x = w.start("x");
    assert_eq!(service_tools(&w.b, &x), TOOLS);
    let ming = w.a.start("ming");
    // The next start gets the tools as they are then.
    let again = |tools: &[&str], start: &dyn Fn()| {
        w.b.end(&x);
        w.b.script(json!({}), json!({}), &[&x]);
        start();
        assert_eq!(service_tools(&w.b, &x), tools);
    };
    set(&w.a, "write", "off");
    again(&["jira_read"], &|| {
        let path = format!("/api/machines/b/api/sessions/{}/resume", id(&x));
        let r = w.a.page("POST", &path, "{}");
        assert_eq!(r.status, 200, "{}", r.body);
    });
    set(&w.a, "write", "allow");
    again(&TOOLS, &|| {
        wait_until("the mail", || w.a.send(&ming, &x, "hi").is_ok());
    });
}

/// A session of the fake machine: ended, so anyone's.
const FAKE_LIST: &str = r#"{"sessions":[{"id":"S1","title":"s1","agentName":"Fake","cwd":"/srv",
    "updatedAt":1,"state":"ended","owner":null}],"seq":0,"run":"r"}"#;

/// Makes the machine `b` of `a` a fake one, which answers a list of tools with `put`.
fn fake_b(a: &Hub, put: fn() -> Answer) -> FakeRemote {
    let respond = move |seen: &Seen, _: usize| match (&*seen.method, &*seen.path) {
        ("PUT", _) => put(),
        ("GET", "/api/sessions") => Answer::json(200, FAKE_LIST),
        _ => Answer::json(200, r#"{"id":"S1"}"#),
    };
    let fake = fake_remote(&a.c, Arc::new(respond));
    connect_route(&a.c, "b", route_to(fake.port, &fake.token));
    fake
}

fn taken() -> Answer {
    Answer::json(204, "")
}

/// The changes `fake` was asked for since the first `after`, and the number each request showed.
fn asked_for(fake: &FakeRemote, after: usize) -> Vec<(String, Option<String>)> {
    let seen = fake.seen().into_iter();
    let changes = seen.filter(|seen| seen.method != "GET").skip(after);
    changes
        .map(|seen| {
            let number = seen.header(SERVICES).map(str::to_string);
            (format!("{} {}", seen.method, seen.path), number)
        })
        .collect()
}

/// Starts, resumes and mails session `S1` of the fake machine `b`, and takes it over: the requests
/// in that order.
const STARTS: [&str; 3] = [
    "POST /api/sessions",
    "POST /api/sessions/S1/resume",
    "POST /api/sessions/S1/mail",
];
const TAKE_OVER: &str = "POST /api/sessions/S1/take-over";

fn start_all(a: &Hub) {
    let post = |rest: &str| {
        let r = a.page("POST", &format!("/api/machines/b/api/{rest}"), "{}");
        assert_eq!(r.status, 200, "{}", r.body);
    };
    let ming = a.start("ming");
    wait_until("the fake's session", || {
        let list = a.tool(&ming, "list_sessions", json!({})).unwrap();
        list.contains("\"S1\"")
    });
    post("sessions");
    post("sessions/S1/resume");
    a.send(&ming, &json!({"id": "S1"}), "hi").unwrap();
    post("sessions/S1/take-over");
}

#[test]
fn the_list_is_sent_before_each_start() {
    let (a, _jira) = hub_with_jira(|_| {});
    let off = json!({"machine": "b", "agent": "of-b", "on": false});
    switch(&a, off);
    let project = json!({"machine": "b", "project": "p", "kind": "codex", "on": false});
    switch(&a, project);
    switch(
        &a,
        json!({"machine": "local", "agent": "of-a", "on": false}),
    );
    let fake = fake_b(&a, taken);
    start_all(&a);

    let lists: Vec<Seen> = fake
        .seen()
        .into_iter()
        .filter(|s| s.method == "PUT")
        .collect();
    let number = sha256(&lists[0].body);
    let list: Value = serde_json::from_str(&lists[0].body).unwrap();
    let tool = |name: &str| {
        json!({"service": "Jira", "name": format!("jira_{name}"), "title": null,
            "description": format!("What {name} does."), "inputSchema": {"type": "object"},
            "annotations": null})
    };
    let switches = json!({"off": ["of-b"], "projects": {"p": {"codex": false}}});
    let tools = ["read", "write"].map(tool);
    let service = json!({"tools": tools, "switches": switches});
    assert_eq!(list, json!({ "services": [service] }));

    let put = (format!("PUT /api/service-tools/{number}"), None);
    let mut expected = Vec::new();
    for start in STARTS {
        expected.push(put.clone());
        expected.push((start.to_string(), Some(number.clone())));
    }
    expected.push((TAKE_OVER.to_string(), None));
    assert_eq!(asked_for(&fake, 0), expected);
}

/// The starts and the take-over without a list.
fn without_a_list() -> Vec<(String, Option<String>)> {
    let all = STARTS.into_iter().chain([TAKE_OVER]);
    all.map(|request| (request.to_string(), None)).collect()
}

#[test]
fn nothing_is_sent_when_it_is_of_no_use() {
    // Signed in to nothing.
    let a = hub();
    let fake = fake_b(&a, taken);
    start_all(&a);
    assert_eq!(asked_for(&fake, 0), without_a_list());

    let (a, _jira) = hub_with_jira(|_| {});
    let fake = fake_b(&a, taken);
    let machines = a.c.machines();
    machines.set_features_for_test(&"b".to_string(), &["files", "request-replies"]);
    start_all(&a);
    assert_eq!(asked_for(&fake, 0), without_a_list());
}

#[test]
fn a_list_not_taken_does_not_keep_a_session_from_starting() {
    for put in [|| Answer::json(500, "{}"), Answer::cut_off] {
        let (a, _jira) = hub_with_jira(|_| {});
        let fake = fake_b(&a, put);
        start_all(&a);
        let mut asked = asked_for(&fake, 0);
        asked.retain(|(request, _)| !request.starts_with("PUT"));
        assert_eq!(asked, without_a_list());
        let line = "Machine box-b did not take the list of the services' tools";
        assert_eq!(log(&a.c).matches(line).count(), STARTS.len());
    }
}

#[test]
fn a_page_cannot_name_a_list() {
    let (a, jira) = hub_with_jira(|_| {});
    let fake = fake_b(&a, taken);
    let origin = origin(&a.c);
    let made_up = sha256("made up");
    let headers = [
        ("Cookie", a.cookie.as_str()),
        ("Origin", origin.as_str()),
        JSON,
        (SERVICES, made_up.as_str()),
    ];
    let post = |rest: &str| {
        let path = format!("/api/machines/b/api/{rest}");
        let r = a.c.req("POST", &path, &headers, Some("{}"));
        assert_eq!(r.status, 200, "{}", r.body);
    };
    post("sessions/S1/prompts");
    post("sessions");
    let asked = asked_for(&fake, 0);
    let number = asked[1].0.strip_prefix("PUT /api/service-tools/").unwrap();
    assert_ne!(number, made_up);
    let expected = [
        ("POST /api/sessions/S1/prompts".to_string(), None),
        (format!("PUT /api/service-tools/{number}"), None),
        ("POST /api/sessions".to_string(), Some(number.to_string())),
    ];
    assert_eq!(asked, expected);

    let r = a.page("DELETE", "/api/services/jira/sign-in", "{}");
    assert_eq!(r.status, 204, "{}", r.body);
    post("sessions");
    assert_eq!(
        asked_for(&fake, 3),
        [("POST /api/sessions".to_string(), None)]
    );
    assert!(jira.calls().is_empty());
}

#[test]
fn off_for_an_agent_there() {
    let w = world();
    let other = other_claude(&w.b);
    let work = work_text(&w.b.c);
    let given = |agent: &str, cwd: &str| service_tools(&w.b, &w.start_in(agent, cwd, ""));
    let agent = |on: bool| {
        switch(&w.a, json!({"machine": "b", "agent": w.b.agent, "on": on}));
    };
    agent(false);
    assert_eq!(given(&w.b.agent, &work), NONE);
    assert_eq!(given(&other, &work), TOOLS);
    agent(true);

    let (repo, key) = repo(&w.b);
    let repo = repo.to_str().unwrap();
    let off = json!({"machine": "b", "project": key, "kind": "claude", "on": false});
    switch(&w.a, off);
    assert_eq!(given(&w.b.agent, repo), NONE);
    assert_eq!(given(&w.b.agent, &work), TOOLS);
    let own = w.a.start("");
    assert_eq!(service_tools(&w.a, &own), TOOLS);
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

// ---- telling of changes ----

const CHANGES: &str = "/api/service-changes";

fn sign_out(hub: &Hub) {
    let r = hub.page("DELETE", "/api/services/jira/sign-in", "{}");
    assert_eq!(r.status, 204, "{}", r.body);
}

#[test]
fn off_here_ends_the_question_there() {
    let w = world();
    set(&w.a, "write", "ask");
    let x = w.start("long");
    let turn_off: [(&dyn Fn(), &str); 2] = [
        (&|| set(&w.a, "write", "off"), TURNED_OFF),
        (&|| sign_out(&w.a), NOT_CONNECTED),
    ];
    for (turn_off, told) in turn_off {
        set(&w.a, "write", "ask");
        let call = Call::start(&w.b, &x, "jira_write");
        asked(&w.b, &x, 1);
        turn_off();
        assert_eq!(call.outcome(), err(told));
        assert_eq!(questions(&w.b, &x), []);
    }
    assert!(w.jira.calls().is_empty());
}

#[test]
fn turned_off_there_while_it_runs() {
    let w = world();
    let (repo, key) = repo(&w.b);
    let x = w.start_in(&w.b.agent, repo.to_str().unwrap(), "long");
    let of_agent = |on: bool| {
        let body = json!({"machine": "b", "agent": w.b.agent, "on": on});
        switch(&w.a, body);
    };
    let of_project = |on: Value| {
        let body = json!({"machine": "b", "project": key, "kind": "claude", "on": on});
        switch(&w.a, body);
    };
    let turns: [&dyn Fn(bool); 2] = [&of_agent, &|on| {
        of_project(if on { Value::Null } else { json!(false) });
    }];
    for turn in turns {
        set(&w.a, "write", "ask");
        let call = Call::start(&w.b, &x, "jira_write");
        asked(&w.b, &x, 1);
        turn(false);
        assert_eq!(call.outcome(), err(OFF_HERE));
        assert_eq!(questions(&w.b, &x), []);
        assert_eq!(w.b.tool(&x, "jira_read", json!({})), err(OFF_HERE));
        let calls = w.jira.calls().len();
        turn(true);
        assert_eq!(w.b.tool(&x, "jira_read", json!({})), done());
        assert_eq!(w.jira.calls().len(), calls + 1);
    }
    assert!(w.jira.calls().iter().all(|call| call.tool == "read"));
}

#[test]
fn a_change_missed_while_away() {
    let w = world();
    set(&w.a, "write", "ask");
    let x = w.start("long");
    let call = Call::start(&w.b, &x, "jira_write");
    asked(&w.b, &x, 1);
    w.disconnect();
    set(&w.a, "write", "off");
    assert_eq!(questions(&w.b, &x).len(), 1);
    w.connect();
    assert_eq!(call.outcome(), err(TURNED_OFF));
    assert_eq!(questions(&w.b, &x), []);
    assert!(w.jira.calls().is_empty());
}

/// Makes the machine `m` of `a` a fake one, where every session started is `S1` and goes on.
fn fake_machine(a: &Hub, m: &str) -> FakeRemote {
    let mut list: Value = serde_json::from_str(FAKE_LIST).unwrap();
    list["sessions"][0]["state"] = json!("running");
    list["sessions"][0]["owner"] = json!(sha256("launch"));
    let list = list.to_string();
    let respond = move |seen: &Seen, _: usize| match (&*seen.method, &*seen.path) {
        ("PUT", _) | (_, CHANGES) => taken(),
        ("GET", "/api/sessions") => Answer::json(200, &list),
        _ => {
            let mut answer = Answer::json(200, r#"{"id":"S1"}"#);
            let launch = ("x-alweice-launch", "S1:launch".to_string());
            answer.headers.push(launch);
            answer
        }
    };
    let fake = fake_remote(&a.c, Arc::new(respond));
    connect_route(&a.c, m, route_to(fake.port, &fake.token));
    fake
}

#[test]
fn only_those_concerned_are_told() {
    let (a, _jira) = hub_with_jira(|_| {});
    let machines = ["with", "without", "old", "offline"];
    let [with, without, old, offline] = machines.map(|m| fake_machine(&a, m));
    let start = |m: &str| {
        let r = a.page("POST", &format!("/api/machines/{m}/api/sessions"), "{}");
        assert_eq!(r.status, 200, "{}", r.body);
    };
    for m in ["with", "old", "offline"] {
        start(m);
    }
    let table = a.c.machines();
    table.set_features_for_test(&"old".to_string(), &["files"]);
    let gone = "offline".to_string();
    a.c.rt
        .block_on(table.disconnect(&gone, Reason::Disconnected));

    let told = |fake: &FakeRemote| fake.seen_at(CHANGES);
    set(&a, "write", "off");
    wait_until("the change", || told(&with).len() == 1);
    let body = &told(&with)[0].body;
    assert_eq!(body, "{}");
    // The one told of nothing before is told of the next change, and of that alone.
    start("without");
    set(&a, "write", "allow");
    wait_until("the next change", || {
        told(&with).len() == 2 && !told(&without).is_empty()
    });
    assert_eq!(told(&without).len(), 1);
    assert!(told(&old).is_empty() && told(&offline).is_empty());
    let line = "was not told of a change of the services";
    assert!(!log(&a.c).contains(line));
}

#[test]
fn a_change_is_only_a_hint() {
    let w = world();
    let change = |body: &str| with_token(&w.b.c, "POST", CHANGES, body, None);
    let r = browser(&w.b.c, &w.b.cookie, "POST", CHANGES, Some("{}"));
    assert_eq!(code(&r), (403, "TOKEN_REQUIRED".to_string()));
    let there = format!("/api/machines/b{CHANGES}");
    let not_forwarded = (404, "NOT_FORWARDED".to_string());
    assert_eq!(code(&w.a.page("POST", &there, "{}")), not_forwarded);
    let r = with_token(&w.a.c, "POST", &there, "{}", None);
    assert_eq!(code(&r), not_forwarded);
    assert_eq!(code(&change("[]")), (400, "BAD_REQUEST".to_string()));

    set(&w.a, "write", "ask");
    let x = w.start("long");
    let call = Call::start(&w.b, &x, "jira_write");
    let question = asked(&w.b, &x, 1);
    // Told of nothing that was asked for before the changes.
    let mut seen = relay(&w.b);
    w.wait_relays(2);
    for _ in 0..3 {
        let r = change("{}");
        assert_eq!((r.status, r.body.as_str()), (204, ""));
        // The owner is asked again.
        request(&mut seen);
    }
    w.b.tool(&x, "list_sessions", json!({})).unwrap();
    assert_eq!(asked(&w.b, &x, 1), question);
    w.answer(&x, &question, "allow");
    assert_eq!(call.outcome(), done());
    assert_eq!(w.jira.calls().len(), 1);
}

// ---- another owner ----

/// Another Hub signed in to a Jira of its own, which has the machine `b` too.
fn other_owner(w: &World) -> (Hub, FakeService) {
    let (c, jira) = hub_with_jira(|_| {});
    connect_to(&c.c, "b", &w.b.c);
    w.wait_relays(2);
    (c, jira)
}

fn take_over(hub: &Hub, session: &Value) {
    let path = format!("/api/machines/b/api/sessions/{}/take-over", id(session));
    let r = hub.page("POST", &path, "{}");
    assert_eq!(r.status, 200, "{}", r.body);
}

#[test]
fn taken_over_it_uses_the_new_owners() {
    let w = world();
    let x = w.start("");
    let (c, jira) = other_owner(&w);
    set(&c, "write", "off");
    take_over(&c, &x);
    assert_eq!(w.b.tool(&x, "jira_read", json!({})), done());
    assert_eq!(w.b.tool(&x, "jira_write", json!({})), err(TURNED_OFF));
    assert_eq!(jira.calls().len(), 1);
    sign_out(&c);
    assert_eq!(w.b.tool(&x, "jira_read", json!({})), err(NOT_CONNECTED));
    assert_eq!(jira.calls().len(), 1);
    assert!(w.jira.calls().is_empty());
}

/// The agent waits half a second for the user, and is told to go on.
#[test]
fn taken_over_the_permission_is_gone() {
    let w = world_with(|c| c.tool_wait = Some(Duration::from_millis(75_500)));
    set(&w.a, "write", "ask");
    let x = w.start("long");
    let (c, jira) = other_owner(&w);
    set(&c, "write", "ask");
    let write = || Call::start(&w.b, &x, "jira_write").outcome();
    let not_yet = |told: Result<String, String>| {
        let told = told.unwrap();
        assert!(told.starts_with("The user has not answered yet"), "{told}");
    };
    not_yet(write());
    w.answer(&x, &asked(&w.b, &x, 1), "allow");
    wait_until("the message", || {
        let message = "[Alweice Hub] The user answered: allowed.";
        let given = w.b.given(&x);
        given.iter().any(|(_, text)| text.starts_with(message))
    });
    take_over(&c, &x);
    not_yet(write());
    asked(&w.b, &x, 1);
    assert!(jira.calls().is_empty() && w.jira.calls().is_empty());
}

// ---- the sign-in ----

/// A browser of `hub` that follows its machines too.
fn page(hub: &Hub) -> Socket {
    let origin = origin(&hub.c);
    let headers = [("Cookie", hub.cookie.as_str()), ("Origin", origin.as_str())];
    try_connect(&hub.c, "since=0&m=", &headers).unwrap_or_else(|e| panic!("{e:?}"))
}

/// Whether one of the files under `dir` has `text` in it.
fn is_in(dir: &std::path::Path, text: &str) -> bool {
    let has = |file: std::path::PathBuf| {
        let bytes = fs::read(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
        bytes
            .windows(text.len())
            .any(|part| part == text.as_bytes())
    };
    files_under(dir).into_iter().any(has)
}

/// The tokens, the codes and the verifiers stay in A's database: nothing A or B answers, says or
/// logs has one, nor does what the agents are given, and nor does any file of B's.
#[test]
fn no_secret_leaves_this_hub() {
    let mut w = world();
    let mut sockets = [page(&w.a), page(&w.b), relay(&w.b)];
    w.wait_relays(2);
    let mut said = String::new();
    let mut ask = |hub: &Hub, method: &str, path: &str, body: Option<&str>| {
        let r = browser(&hub.c, &hub.cookie, method, path, body);
        assert!(r.status < 300, "{method} {path}: {}", r.body);
        said += &format!("{:?}{}", r.headers, r.body);
        r
    };

    // Once more, to see what is answered.
    ask(&w.a, "DELETE", "/api/services/jira/sign-in", None);
    let r = ask(&w.a, "POST", "/api/services/jira/connect", Some("{}"));
    let url = r.json()["url"].as_str().unwrap().to_string();
    let back = json!({"state": state_of(&url), "code": w.jira.authorize(&url)}).to_string();
    ask(&w.a, "POST", "/api/services/callback", Some(&back));
    wait_until("the tools", || {
        let r = browser(&w.a.c, &w.a.cookie, "GET", "/api/services", None);
        r.json()["services"][0]["listedAt"].is_i64()
    });

    set(&w.a, "write", "ask");
    let (own, x) = (w.a.start("long"), w.start("long"));
    let read = |hub: &Hub, session: &Value| hub.tool(session, "jira_read", json!({}));
    assert_eq!(read(&w.a, &own), done());
    assert_eq!(read(&w.b, &x), done());
    let call = Call::start(&w.b, &x, "jira_write");
    w.answer(&x, &asked(&w.b, &x, 1), "allow_session");
    assert_eq!(call.outcome(), done());
    let first = w.jira.newest_refresh_token();
    w.jira.expire();
    assert_eq!(read(&w.b, &x), done());
    let renewed = w.jira.newest_refresh_token();
    assert_ne!(renewed, first);
    // The search finds one where it is.
    let has = |file: &str| {
        let file = fs::read(w.a.c.data_dir().join(file)).unwrap_or_default();
        file.windows(renewed.len())
            .any(|part| part == renewed.as_bytes())
    };
    assert!(has("hub.db") || has("hub.db-wal"));

    for hub in [&w.a, &w.b] {
        for path in [
            "services", "hub", "sessions", "agents", "machines", "launches",
        ] {
            ask(hub, "GET", &format!("/api/{path}"), None);
        }
    }
    ask(
        &w.a,
        "GET",
        &format!("/api/sessions/{}/items", id(&own)),
        None,
    );
    let there = format!("sessions/{}/items", id(&x));
    ask(&w.a, "GET", &format!("/api/machines/b/api/{there}"), None);
    ask(&w.b, "GET", &format!("/api/{there}"), None);
    ask(&w.a, "DELETE", "/api/services/jira/sign-in", None);
    assert_eq!(read(&w.b, &x), err(NOT_CONNECTED));
    let revoked = || {
        w.jira
            .seen(Step::Revoke)
            .iter()
            .any(|seen| seen.body["token"] == *renewed)
    };
    wait_until("the revocation", revoked);

    // After everything else on the sockets of both.
    for hub in [&w.a, &w.b] {
        hub.c.sessions().publish("mark", None, json!({}));
    }
    for socket in &mut sockets {
        let events = until(socket, |e| e["type"] == "mark" && e["machine"] == "local");
        said += &json!(events).to_string();
    }
    for name in ["hub.request", "session.request_closed"] {
        assert!(said.contains(name), "no {name}");
    }
    for hub in [&w.a, &w.b] {
        said += &log(&hub.c);
        said += &fs::read_to_string(log_path(&hub.c)).unwrap();
    }
    // No file is held any more, and what was only in the database's log is in the database.
    w.b.c.stop();
    let secrets = w.jira.secrets();
    // Two sign-ins and a renewal: a code, a verifier and two tokens each, but for the renewal.
    assert!(secrets.len() >= 10, "{}", secrets.len());
    let theirs = w.b.c.dir.path();
    assert!(is_in(theirs, id(&x)));
    for secret in secrets {
        assert!(!said.contains(&secret), "{secret} was said");
        assert!(!is_in(theirs, &secret), "{secret} is in a file of B's");
    }
}
