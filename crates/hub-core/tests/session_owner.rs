//! Whose a running session is (PRD-57): the Hub that started it or took it over is the only one
//! that talks to it. Hub A or D asks through its machine `m1`, which is B, another core in this
//! process (`connect_to`), or a fake one (`common::remote`) where what A sends must be seen.

#![cfg(feature = "test-hooks")]

mod common;

use std::io::Write;
use std::net::TcpStream;
use std::sync::Arc;
use std::time::Duration;

use common::live::{
    self, add_agent, assert_error, call_names, create_body, delay, ev, live, on_prompt, request,
    wait_until, work_text, write_script,
};
use common::machines::{browser, connect_route, connect_to, route_to};
use common::quota::{cli, until};
use common::remote::{Answer, FakeRemote, Seen, fake_remote, fake_remote_holding};
use common::{JSON, Resp, Socket, TestCore, origin, sign_in};
use hub_core::machines::Reason;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const LAUNCH: &str = "x-alweice-launch";
const ELSEWHERE: &str = "This session was started by another Hub.";
const ENDED: &str = "This session has ended.";
const LONG_TURN: u64 = 1_000_000;

fn sha256(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A core on the script driver, with a signed-in browser and an agent. A turn runs until the
/// session ends.
struct Hub {
    c: TestCore,
    cookie: String,
    agent: String,
}

/// Who asks: the core's own page, or a program with its token and the launch it shows.
#[derive(Clone, Copy)]
enum By<'a> {
    Page,
    Token(Option<&'a str>),
}

/// A session that was started, as the answer told it.
struct Started {
    id: String,
    view: Value,
    launch: Option<String>,
}

impl Started {
    fn launch(&self) -> &str {
        self.launch.as_deref().expect("a launch")
    }
}

fn path(id: &str, rest: &str) -> String {
    format!("/api/sessions/{id}/{rest}")
}

/// The launch an answer about session `id` gives, checked to be of the form it must have.
fn launch_of(r: &Resp, id: &str) -> Option<String> {
    let value = r.header(LAUNCH)?;
    let (session, launch) = value.split_once(':').expect("<session>:<launch>");
    assert_eq!(session, id);
    assert_eq!(launch.len(), 64, "{launch}");
    assert!(
        launch
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
        "{launch}"
    );
    Some(launch.to_string())
}

fn hub() -> Hub {
    let c = live::core();
    let cookie = sign_in(&c);
    let agent = add_agent(&c, None, "Work");
    let hub = Hub { c, cookie, agent };
    hub.script(json!({}), &[]);
    hub
}

impl Hub {
    /// Writes the script: every start gets `start`, a new session an id of its own, a prompt a
    /// turn that does not end, and the sessions of `resumable` have a history.
    fn script(&self, start: Value, resumable: &[&Started]) {
        let mut start = start;
        start["agentSessionId"] = Value::Null;
        let mut script = live(start, on_prompt(json!([delay(LONG_TURN)])));
        for s in resumable {
            let as_id = s.view["agentSessionId"].as_str().unwrap();
            script["history"][as_id] = json!({"items": [], "title": null, "updatedAt": null});
        }
        write_script(&self.c, script);
    }

    fn ask(&self, by: By, method: &str, path: &str, body: Option<&str>) -> Resp {
        match by {
            By::Page => browser(&self.c, &self.cookie, method, path, body),
            By::Token(launch) => {
                let bearer = self.c.bearer();
                let mut headers = vec![("Authorization", bearer.as_str()), JSON];
                if let Some(launch) = launch {
                    headers.push((LAUNCH, launch));
                }
                self.c.req(method, path, &headers, body)
            }
        }
    }

    fn started(&self, r: &Resp, status: u16) -> Started {
        assert_eq!(r.status, status, "{}", r.body);
        let view = r.json();
        let id = view["id"].as_str().unwrap().to_string();
        Started {
            launch: launch_of(r, &id),
            id,
            view,
        }
    }

    fn start(&self, by: By, text: &str) -> Started {
        let body = create_body(&self.agent, &work_text(&self.c), text);
        self.started(&self.ask(by, "POST", "/api/sessions", Some(&body)), 201)
    }

    fn resume(&self, by: By, id: &str) -> Resp {
        self.ask(by, "POST", &path(id, "resume"), Some("{}"))
    }

    fn take_over(&self, by: By, id: &str) -> Resp {
        self.ask(by, "POST", &path(id, "take-over"), Some("{}"))
    }

    /// The session in the list; `None` when it is not there.
    fn listed(&self, id: &str) -> Option<Value> {
        live::list(&self.c).into_iter().find(|s| s["id"] == id)
    }

    fn owner(&self, id: &str) -> Value {
        let session = self.listed(id).expect("a session in the list");
        session.get("owner").expect("an owner").clone()
    }

    fn end(&self, id: &str) {
        let r = self.ask(By::Token(None), "POST", &path(id, "end"), Some("{}"));
        assert_eq!(r.status, 202, "{}", r.body);
        wait_until("the session to end", || {
            self.listed(id).unwrap()["state"] == "ended"
        });
    }

    fn starts(&self) -> usize {
        call_names(&self.c).iter().filter(|c| *c == "start").count()
    }

    /// Waits until a turn of the session runs.
    fn in_a_turn(&self, id: &str) {
        wait_until("a turn", || self.listed(id).unwrap()["turnRunning"] == true);
    }
}

/// The next `session.updated` of the session for which `pick` holds.
fn updated(socket: &mut Socket, id: &str, pick: impl Fn(&Value) -> bool) -> Value {
    until(socket, |e| {
        e["type"] == "session.updated" && e["session"] == id && pick(&e["data"])
    })
    .pop()
    .unwrap()["data"]
        .clone()
}

// ---- the Hub the session is on ----

#[test]
fn a_session_started_from_the_page_is_the_hubs_own() {
    let b = hub();
    let s = b.start(By::Page, "");
    assert_eq!(s.launch, None);
    assert_eq!(s.view["owner"], "self");
    assert_eq!(b.owner(&s.id), "self");

    b.end(&s.id);
    b.script(json!({}), &[&s]);
    let r = b.resume(By::Page, &s.id);
    let again = b.started(&r, 200);
    assert_eq!(again.launch, None);
    assert_eq!(again.view["owner"], "self");
    assert_eq!(b.owner(&s.id), "self");
}

#[test]
fn a_session_started_with_the_token_gives_a_launch() {
    let b = hub();
    let s = b.start(By::Token(None), "");
    assert_eq!(s.view["owner"], sha256(s.launch()));
    assert_eq!(b.owner(&s.id), sha256(s.launch()));

    b.end(&s.id);
    b.script(json!({}), &[&s]);
    let again = b.started(&b.resume(By::Token(Some(s.launch())), &s.id), 200);
    assert_ne!(again.launch(), s.launch());
    assert_eq!(again.view["owner"], sha256(again.launch()));
    assert_eq!(b.owner(&s.id), sha256(again.launch()));
}

#[test]
fn a_start_that_fails_gives_no_launch() {
    let b = hub();
    let s = b.start(By::Token(None), "");
    b.end(&s.id);
    b.script(
        json!({"error": {"kind": "protocol", "message": "boom"}}),
        &[&s],
    );

    let r = b.resume(By::Token(None), &s.id);
    assert_eq!((r.status, r.code().as_str()), (424, "AGENT_START_FAILED"));
    assert_eq!(r.header(LAUNCH), None);
    assert_eq!(b.owner(&s.id), Value::Null);

    let body = create_body(&b.agent, &work_text(&b.c), "");
    let r = b.ask(By::Token(None), "POST", "/api/sessions", Some(&body));
    assert_eq!((r.status, r.code().as_str()), (424, "AGENT_START_FAILED"));
    assert_eq!(r.header(LAUNCH), None);
}

#[test]
fn resuming_a_running_session_is_for_its_owner() {
    let b = hub();
    let own = b.start(By::Page, "");
    let other = b.start(By::Token(None), "");
    let starts = b.starts();

    for (s, by) in [(&own, By::Page), (&other, By::Token(Some(other.launch())))] {
        let again = b.started(&b.resume(by, &s.id), 200);
        assert_eq!(again.launch, None);
        assert_eq!(again.view["owner"], s.view["owner"]);
    }
    for (s, by) in [
        (&own, By::Token(None)),
        (&own, By::Token(Some(other.launch()))),
        (&other, By::Page),
        (&other, By::Token(None)),
        (&other, By::Token(Some(&"0".repeat(64)))),
    ] {
        let r = b.resume(by, &s.id);
        assert_error(&r, 409, "STARTED_ELSEWHERE", ELSEWHERE);
        assert_eq!(r.header(LAUNCH), None);
        assert_eq!(b.owner(&s.id), s.view["owner"]);
    }
    assert_eq!(b.starts(), starts);
}

#[test]
fn two_hubs_resuming_at_once_start_it_once() {
    let b = hub();
    let s = b.start(By::Page, "");
    b.end(&s.id);
    b.script(json!({"delayMs": 500}), &[&s]);
    let starts = b.starts();

    let mut answers: Vec<Resp> = std::thread::scope(|scope| {
        let both = [(); 2].map(|()| scope.spawn(|| b.resume(By::Token(None), &s.id)));
        wait_until("the start", || {
            b.listed(&s.id).unwrap()["state"] == "running"
        });
        // Not started yet, and somebody's all the same.
        assert!(b.owner(&s.id).is_string());
        both.into_iter().map(|t| t.join().unwrap()).collect()
    });
    answers.sort_by_key(|r| r.status);
    let won = b.started(&answers[0], 200);
    assert_eq!(b.owner(&s.id), sha256(won.launch()));
    assert_error(&answers[1], 409, "STARTED_ELSEWHERE", ELSEWHERE);
    assert_eq!(b.starts(), starts + 1);
}

#[test]
fn a_refused_resume_still_takes_the_replaced_session_off() {
    let b = hub();
    let running = b.start(By::Token(None), "hi");
    let empty = b.start(By::Page, "");
    let body = json!({ "replaces": empty.id }).to_string();
    let r = b.ask(By::Page, "POST", &path(&running.id, "resume"), Some(&body));
    assert_error(&r, 409, "STARTED_ELSEWHERE", ELSEWHERE);
    wait_until("the empty session to go", || b.listed(&empty.id).is_none());
    assert_eq!(b.owner(&running.id), running.view["owner"]);
}

#[test]
fn taking_over_changes_the_owner_and_nothing_else() {
    let b = hub();
    let s = b.start(By::Page, "hi");
    b.in_a_turn(&s.id);
    let starts = b.starts();
    let mut events = cli(&b.c);

    let taken = b.started(&b.take_over(By::Token(None), &s.id), 200);
    let owner = sha256(taken.launch());
    assert_eq!(taken.view["owner"], owner);
    assert_eq!(b.owner(&s.id), owner);
    updated(&mut events, &s.id, |data| data["owner"] == owner);

    // The one that has it already keeps its launch.
    let again = b.started(&b.take_over(By::Token(Some(taken.launch())), &s.id), 200);
    assert_eq!(again.launch, None);
    assert_eq!(again.view["owner"], owner);

    let back = b.started(&b.take_over(By::Page, &s.id), 200);
    assert_eq!(back.launch, None);
    assert_eq!(back.view["owner"], "self");
    let next = updated(&mut events, &s.id, |_| true);
    assert_eq!(next["owner"], "self", "one event for each change: {next}");

    let session = b.listed(&s.id).unwrap();
    assert_eq!(session["owner"], "self");
    assert_eq!(session["turnRunning"], true);
    assert_eq!(b.starts(), starts);
}

#[test]
fn only_a_running_session_is_taken_over() {
    let b = hub();
    let s = b.start(By::Page, "");
    b.end(&s.id);
    for by in [By::Page, By::Token(None)] {
        let r = b.take_over(by, &s.id);
        assert_error(&r, 409, "SESSION_ENDED", ENDED);
        assert_eq!(r.header(LAUNCH), None);
        let r = b.take_over(by, "01JF9QZZZZZZZZZZZZZZZZZZZZ");
        assert_error(&r, 404, "SESSION_NOT_FOUND", "Session not found.");
    }
}

#[test]
fn an_ended_session_has_no_owner() {
    let b = hub();
    let s = b.start(By::Token(None), "");
    b.script(json!({}), &[&s]);
    let mut events = cli(&b.c);
    b.end(&s.id);
    let data = updated(&mut events, &s.id, |data| data["state"] == "ended");
    assert_eq!(data.get("owner"), Some(&Value::Null));
    assert_eq!(b.owner(&s.id), Value::Null);
    let items = live::items(&b.c, &s.id);
    assert_eq!(items["session"].get("owner"), Some(&Value::Null));
}

// ---- the Hub that asks through a machine ----

fn on_m1(path: &str) -> String {
    format!("/api/machines/m1{path}")
}

/// What A's page asks of its machine `m1`. No answer to a browser has a launch.
fn through(a: &Hub, method: &str, path: &str, body: Option<&str>) -> Resp {
    let r = a.ask(By::Page, method, &on_m1(path), body);
    assert_eq!(r.header(LAUNCH), None, "{method} {path}");
    r
}

/// A new session on B, asked for by A's page.
fn start_through(a: &Hub, b: &Hub, text: &str) -> Started {
    let body = create_body(&b.agent, &work_text(&b.c), text);
    a.started(&through(a, "POST", "/api/sessions", Some(&body)), 201)
}

/// The launch `hub` keeps for the session on its machine `m1`.
fn kept(hub: &Hub, id: &str) -> Option<String> {
    let db = hub.c.db();
    let mut rows = db
        .prepare("SELECT launch FROM started WHERE machine_id = 'm1' AND session_id = ?1")
        .unwrap();
    let mut found = rows
        .query_map([id], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap);
    found.next()
}

/// Sends A's page's request and goes away once `sent` holds, before any answer.
fn ask_and_leave(a: &Hub, path: &str, body: &str, sent: impl FnMut() -> bool) {
    let request = format!(
        "POST {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nCookie: {}\r\nOrigin: {}\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        on_m1(path),
        a.c.port,
        a.cookie,
        origin(&a.c),
        body.len()
    );
    let mut socket = TcpStream::connect(("127.0.0.1", a.c.port)).unwrap();
    socket.write_all(request.as_bytes()).unwrap();
    wait_until("the request to get there", sent);
    drop(socket);
    // Nothing outside A shows when it noticed. Too short a wait only makes the test weaker: it
    // passes either way.
    std::thread::sleep(Duration::from_millis(300));
}

fn is_take_over(seen: &Seen) -> bool {
    seen.path.ends_with("/take-over")
}

/// A fake `m1` of `a` that gives the launch `n<how many it gave before>` for session `S1` to
/// each take-over, once the test lets it go.
fn fake_giving_launches(a: &Hub) -> FakeRemote {
    let fake = fake_remote_holding(
        &a.c,
        is_take_over,
        Arc::new(|seen, before| {
            let mut answer = Answer::json(200, r#"{"id":"S1"}"#);
            if is_take_over(seen) {
                answer.headers.push((LAUNCH, format!("S1:n{before}")));
            }
            answer
        }),
    );
    connect_route(&a.c, "m1", route_to(fake.port, &fake.token));
    fake
}

#[test]
fn a_launch_from_a_machine_is_kept_here_and_not_given_to_the_browser() {
    let (a, b) = (hub(), hub());
    connect_to(&a.c, "m1", &b.c);

    let s = start_through(&a, &b, "");
    let first = kept(&a, &s.id).expect("the launch of a new session");
    assert_eq!(s.view["owner"], sha256(&first));

    b.end(&s.id);
    b.script(json!({}), &[&s]);
    let r = through(&a, "POST", &path(&s.id, "resume"), Some("{}"));
    assert_eq!(r.status, 200, "{}", r.body);
    let second = kept(&a, &s.id).expect("the launch of a resumed session");
    assert_ne!(second, first);
    assert_eq!(r.json()["owner"], sha256(&second));

    let own = b.start(By::Page, "");
    let r = through(&a, "POST", &path(&own.id, "take-over"), Some("{}"));
    assert_eq!(r.status, 200, "{}", r.body);
    let third = kept(&a, &own.id).expect("the launch of a session taken over");
    assert_eq!(b.owner(&own.id), sha256(&third));
}

#[test]
fn every_request_about_a_session_shows_its_launch() {
    let a = hub();
    let fake = fake_remote(
        &a.c,
        Arc::new(|seen, _| {
            let mut answer = Answer::json(424, "{}");
            if seen.path == "/api/sessions" && seen.method == "POST" {
                answer.headers.push((LAUNCH, "S1:the-launch".to_string()));
            }
            answer
        }),
    );
    connect_route(&a.c, "m1", route_to(fake.port, &fake.token));
    through(&a, "POST", &path("S1", "prompts"), Some("{}"));
    // Kept whatever the status of the answer.
    let r = through(&a, "POST", "/api/sessions", Some("{}"));
    assert_eq!(r.status, 424, "{}", r.body);

    for (method, rest, shown) in [
        ("POST", "S1/interrupt", Some("the-launch")),
        ("DELETE", "S1/queue/p1", Some("the-launch")),
        ("POST", "S1/resume", Some("the-launch")),
        ("GET", "S1/items", Some("the-launch")),
        ("POST", "S2/interrupt", None),
    ] {
        let at = format!("/api/sessions/{rest}");
        through(&a, method, &at, (method != "GET").then_some("{}"));
        let seen = fake.seen_at(&at);
        assert_eq!(seen.last().unwrap().header(LAUNCH), shown, "{at}");
    }
    let before = fake.seen_at("/api/sessions/S1/prompts");
    assert_eq!(before[0].header(LAUNCH), None);
}

#[test]
fn a_browser_that_leaves_does_not_lose_the_launch() {
    let (a, b) = (hub(), hub());
    connect_to(&a.c, "m1", &b.c);
    b.script(json!({"delayMs": 1500}), &[]);
    let body = create_body(&b.agent, &work_text(&b.c), "");
    ask_and_leave(&a, "/api/sessions", &body, || b.starts() == 1);
    wait_until("the session", || !live::list(&b.c).is_empty());
    let id = live::list(&b.c)[0]["id"].as_str().unwrap().to_string();
    wait_until("its launch", || kept(&a, &id).is_some());
    assert_eq!(b.owner(&id), sha256(&kept(&a, &id).unwrap()));

    let a = hub();
    let fake = fake_giving_launches(&a);
    let at = path("S1", "take-over");
    ask_and_leave(&a, &at, "{}", || fake.seen_at(&at).len() == 1);
    assert_eq!(kept(&a, "S1"), None);
    fake.let_one_go();
    wait_until("the launch", || kept(&a, "S1").as_deref() == Some("n0"));
}

#[test]
fn take_overs_of_one_session_go_out_one_at_a_time() {
    let a = hub();
    let fake = fake_giving_launches(&a);
    let at = path("S1", "take-over");
    std::thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                let r = through(&a, "POST", &at, Some("{}"));
                assert_eq!(r.status, 200, "{}", r.body);
            });
        }
        wait_until("the first", || fake.seen_at(&at).len() == 1);
        // A request that must not come can only be waited for. Too short a wait misses a fault,
        // and never fails without one.
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(fake.seen_at(&at).len(), 1);
        fake.let_one_go();
        wait_until("the second", || fake.seen_at(&at).len() == 2);
        fake.let_one_go();
    });
    let seen = fake.seen_at(&at);
    assert_eq!(seen[0].header(LAUNCH), None);
    assert_eq!(seen[1].header(LAUNCH), Some("n0"));
}

// ---- who may talk to it ----

/// Every request that says something to the agent of session `id`, in an order in which each
/// has something to do in a turn of [`busy_script`], with the status it then gets.
fn talking(id: &str) -> [(&'static str, String, Option<&'static str>, u16); 9] {
    [
        ("PUT", path(id, "model"), Some(r#"{"model":"fast"}"#), 200),
        ("PUT", path(id, "mode"), Some(r#"{"mode":"plan"}"#), 200),
        ("POST", path(id, "background/b1/stop"), Some("{}"), 202),
        (
            "POST",
            path(id, "requests/g1-r1"),
            Some(r#"{"optionId":"allow"}"#),
            204,
        ),
        ("POST", path(id, "prompts"), Some(r#"{"text":"two"}"#), 202),
        (
            "POST",
            path(id, "commands"),
            Some(r#"{"name":"compact"}"#),
            202,
        ),
        ("DELETE", path(id, "queue/p3"), None, 204),
        ("POST", path(id, "send-now"), Some("{}"), 202),
        ("POST", path(id, "interrupt"), Some("{}"), 202),
    ]
}

/// A turn with a request open and work in the background, which does not end.
fn busy_script(hub: &Hub) {
    let steps = json!([
        ev(
            "background",
            json!({"items": [
                {"id": "b1", "kind": "shell", "description": "", "startedAt": null, "stoppable": true}
            ]})
        ),
        request("r1"),
    ]);
    let mut rest = on_prompt(steps);
    rest["addPrompts"] = json!([{"read": "never"}]);
    write_script(
        &hub.c,
        live(json!({"agentSessionId": null, "canSendNow": true}), rest),
    );
}

#[test]
fn only_the_owner_talks_to_a_session() {
    let b = hub();
    busy_script(&b);
    let own = b.start(By::Page, "hi");
    let other = b.start(By::Token(None), "hi");
    let wrong = "0".repeat(64);
    for (s, owner, strangers) in [
        (
            &own,
            By::Page,
            vec![By::Token(None), By::Token(Some(other.launch()))],
        ),
        (
            &other,
            By::Token(Some(other.launch())),
            vec![By::Page, By::Token(None), By::Token(Some(&wrong))],
        ),
    ] {
        wait_until("the request", || {
            b.listed(&s.id).unwrap()["state"] == "waiting"
        });
        let calls = call_names(&b.c);
        for by in strangers {
            for (method, path, body, _) in talking(&s.id) {
                let r = b.ask(by, method, &path, body);
                assert_eq!(r.status, 409, "{method} {path}: {}", r.body);
                assert_error(&r, 409, "STARTED_ELSEWHERE", ELSEWHERE);
            }
        }
        assert_eq!(call_names(&b.c), calls, "the agent got something");
        for (method, path, body, status) in talking(&s.id) {
            let r = b.ask(owner, method, &path, body);
            assert_eq!(r.status, status, "{method} {path}: {}", r.body);
        }
    }
}

#[test]
fn what_is_wrong_with_the_request_itself_comes_first() {
    let b = hub();
    let s = b.start(By::Page, "");
    let r = b.ask(By::Token(None), "POST", &path(&s.id, "prompts"), Some("{}"));
    assert_eq!((r.status, r.code().as_str()), (400, "BAD_REQUEST"));
    let body = r#"{"name":"nothing"}"#;
    let r = b.ask(
        By::Token(None),
        "POST",
        &path(&s.id, "commands"),
        Some(body),
    );
    assert_eq!((r.status, r.code().as_str()), (400, "UNKNOWN_COMMAND"));
}

#[test]
fn anyone_does_what_says_nothing_to_the_agent() {
    let b = hub();
    let own = b.start(By::Page, "");
    let other = b.start(By::Token(None), "");
    b.script(json!({}), &[&own, &other]);
    for (s, by) in [(&own, By::Token(None)), (&other, By::Page)] {
        let whole = format!("/api/sessions/{}", s.id);
        for (method, path, body, status) in [
            ("GET", path(&s.id, "items"), None, 200),
            ("PUT", path(&s.id, "pin"), Some(r#"{"pinned":true}"#), 200),
            ("PUT", path(&s.id, "title"), Some(r#"{"title":"T"}"#), 200),
            ("POST", path(&s.id, "seen"), Some("{}"), 204),
            ("POST", path(&s.id, "end"), Some("{}"), 202),
            ("DELETE", whole, None, 204),
        ] {
            let r = b.ask(by, method, &path, body);
            assert_eq!(r.status, status, "{method} {path}: {}", r.body);
        }
        assert!(b.listed(&s.id).is_none());
    }
}

#[test]
fn an_ended_session_says_so_to_anyone() {
    let b = hub();
    let s = b.start(By::Token(None), "");
    b.end(&s.id);
    for by in [By::Page, By::Token(None), By::Token(Some(s.launch()))] {
        for (method, path, body, _) in talking(&s.id) {
            let r = b.ask(by, method, &path, body);
            assert_error(&r, 409, "SESSION_ENDED", ENDED);
        }
    }
}

const TWO: Option<&str> = Some(r#"{"text":"two"}"#);

#[test]
fn a_session_goes_on_being_ours_after_a_restart() {
    let (mut a, b) = (hub(), hub());
    connect_to(&a.c, "m1", &b.c);
    let s = start_through(&a, &b, "hi");
    a.c.restart();
    a.cookie = sign_in(&a.c);
    connect_to(&a.c, "m1", &b.c);
    let r = through(&a, "POST", &path(&s.id, "prompts"), TWO);
    assert_eq!(r.status, 202, "{}", r.body);
}

#[test]
fn a_session_taken_over_is_no_longer_ours() {
    let (a, b) = (hub(), hub());
    connect_to(&a.c, "m1", &b.c);
    let s = start_through(&a, &b, "hi");
    let r = through(&a, "POST", &path(&s.id, "prompts"), TWO);
    assert_eq!(r.status, 202, "{}", r.body);
    assert_eq!(b.take_over(By::Page, &s.id).status, 200);
    let r = through(&a, "POST", &path(&s.id, "prompts"), TWO);
    assert_error(&r, 409, "STARTED_ELSEWHERE", ELSEWHERE);
}

// ---- which sessions are still ours ----

fn owners(a: &Hub) -> Vec<String> {
    let r = a.ask(By::Page, "GET", "/api/launches", None);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json().as_object().unwrap().len(), 1, "{}", r.body);
    serde_json::from_value(r.json()["owners"].clone()).unwrap()
}

/// How many `launches.changed` of A come before the event `mark`, which this sends.
fn changes(a: &Hub, events: &mut Socket, mark: &str) -> usize {
    a.c.sessions().publish(mark, None, json!({}));
    let seen = until(events, |e| e["type"] == mark);
    let changed: Vec<&Value> = seen
        .iter()
        .filter(|e| e["type"] == "launches.changed")
        .collect();
    for e in &changed {
        assert_eq!((&e["session"], &e["data"]), (&Value::Null, &json!({})));
    }
    changed.len()
}

#[test]
fn a_session_the_remote_took_over_is_forgotten() {
    let (a, b) = (hub(), hub());
    connect_to(&a.c, "m1", &b.c);
    let taken = start_through(&a, &b, "");
    let ours = start_through(&a, &b, "");
    let launch = kept(&a, &ours.id);
    assert_eq!(b.take_over(By::Page, &taken.id).status, 200);
    wait_until("the launch to go", || kept(&a, &taken.id).is_none());
    assert_eq!(kept(&a, &ours.id), launch);
}

#[test]
fn what_happened_while_the_machine_was_away_is_found_out_later() {
    let (a, b) = (hub(), hub());
    connect_to(&a.c, "m1", &b.c);
    let taken = start_through(&a, &b, "");
    let ours = start_through(&a, &b, "");
    let machines = a.c.machines();
    a.c.rt
        .block_on(machines.disconnect(&"m1".to_string(), Reason::Disconnected));
    assert_eq!(b.take_over(By::Page, &taken.id).status, 200);
    // That nothing is forgotten can only be waited for, in real time: the core's tasks run on their
    // own runtime, whose clock a test cannot move. Longer than two reads of the list are apart.
    std::thread::sleep(Duration::from_millis(2500));
    assert!(kept(&a, &taken.id).is_some());
    assert!(kept(&a, &ours.id).is_some());

    connect_to(&a.c, "m1", &b.c);
    wait_until("the launch to go", || kept(&a, &taken.id).is_none());
    let r = through(&a, "POST", &path(&ours.id, "prompts"), TWO);
    assert_eq!(r.status, 202, "{}", r.body);
}

#[test]
fn the_page_is_told_which_sessions_are_ours() {
    let (a, b) = (hub(), hub());
    let r = a.c.get("/api/launches");
    assert_eq!((r.status, r.code().as_str()), (401, "UNAUTHORIZED"));
    assert!(owners(&a).is_empty());
    connect_to(&a.c, "m1", &b.c);
    let mut events = cli(&a.c);

    let s = start_through(&a, &b, "");
    let t = start_through(&a, &b, "");
    let ours = |a: &Hub| {
        let mut now = owners(a);
        now.sort();
        now
    };
    let mut both = [&s, &t].map(|s| s.view["owner"].as_str().unwrap().to_string());
    both.sort();
    assert_eq!(ours(&a), both);
    assert_eq!(changes(&a, &mut events, "added"), 2);

    b.end(&s.id);
    wait_until("the launch to go", || kept(&a, &s.id).is_none());
    b.script(json!({}), &[&s]);
    assert_eq!(ours(&a), [t.view["owner"].as_str().unwrap()]);
    until(&mut events, |e| e["type"] == "launches.changed");
    assert_eq!(changes(&a, &mut events, "forgotten"), 0);

    // Another launch for the same session.
    assert_eq!(b.take_over(By::Page, &t.id).status, 200);
    let r = through(&a, "POST", &path(&t.id, "take-over"), Some("{}"));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(ours(&a), [r.json()["owner"].as_str().unwrap()]);
    assert!(changes(&a, &mut events, "replaced") >= 1);

    let r = a.ask(By::Page, "DELETE", "/api/machines/m1", None);
    assert_eq!(r.status, 204, "{}", r.body);
    assert!(ours(&a).is_empty());
    assert_eq!(kept(&a, &t.id), None);
    assert_eq!(changes(&a, &mut events, "removed"), 1);
}

#[test]
fn a_launch_is_nowhere_to_be_read() {
    let (a, b) = (hub(), hub());
    connect_to(&a.c, "m1", &b.c);
    let mut events = [cli(&a.c), cli(&b.c)];
    let mut answers = String::new();
    let mut launches = Vec::new();

    let s = start_through(&a, &b, "");
    launches.push(kept(&a, &s.id).unwrap());
    b.end(&s.id);
    b.script(json!({}), &[&s]);
    for rest in ["resume", "take-over"] {
        if rest == "take-over" {
            assert_eq!(b.take_over(By::Page, &s.id).status, 200);
        }
        let r = through(&a, "POST", &path(&s.id, rest), Some("{}"));
        assert_eq!(r.status, 200, "{}", r.body);
        answers.push_str(&r.body);
        launches.push(kept(&a, &s.id).unwrap());
    }
    for path in ["/api/sessions".to_string(), path(&s.id, "items")] {
        answers.push_str(&through(&a, "GET", &path, None).body);
    }
    answers.push_str(&a.ask(By::Page, "GET", "/api/launches", None).body);
    assert!(answers.contains(&sha256(launches.last().unwrap())));

    let mut told = String::new();
    for (hub, socket) in [&a, &b].into_iter().zip(&mut events) {
        hub.c.sessions().publish("mark", None, json!({}));
        for e in until(socket, |e| e["type"] == "mark") {
            told.push_str(&e.to_string());
        }
        let log = hub.c.data_dir().join("logs").join("core.log");
        told.push_str(&std::fs::read_to_string(log).unwrap_or_default());
    }
    assert!(told.contains(&sha256(&launches[2])));
    launches.dedup();
    assert_eq!(launches.len(), 3);
    for launch in &launches {
        assert!(!answers.contains(launch) && !told.contains(launch));
    }
}
