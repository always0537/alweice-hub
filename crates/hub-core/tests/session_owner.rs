//! Whose a running session is (PRD-57): the Hub that started it or took it over is the only one
//! that talks to it. Hub A or D asks through its machine `m1`, which is B, another core in this
//! process (`connect_to`), or a fake one (`common::remote`) where what A sends must be seen.

#![cfg(feature = "test-hooks")]

mod common;

use common::live::{
    self, add_agent, assert_error, call_names, create_body, delay, live, on_prompt, wait_until,
    work_text, write_script,
};
use common::machines::browser;
use common::quota::{cli, until};
use common::{JSON, Resp, Socket, TestCore, sign_in};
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
