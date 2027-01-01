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
use common::remote::{Answer, FakeRemote, Seen, fake_remote_holding};
use common::{JSON, Resp, TestCore, origin, sha256, sign_in};
use serde_json::{Value, json};

const LAUNCH: &str = "x-alweice-launch";
const ELSEWHERE: &str = "This session was started by another Hub.";
const LONG_TURN: u64 = 1_000_000;

struct Hub {
    c: TestCore,
    cookie: String,
    agent: String,
}

#[derive(Clone, Copy)]
enum By<'a> {
    Page,
    Token(Option<&'a str>),
}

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

    fn take_over(&self, by: By, id: &str) -> Resp {
        self.ask(by, "POST", &path(id, "take-over"), Some("{}"))
    }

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
}

fn on_m1(path: &str) -> String {
    format!("/api/machines/m1{path}")
}

fn through(a: &Hub, method: &str, path: &str, body: Option<&str>) -> Resp {
    let r = a.ask(By::Page, method, &on_m1(path), body);
    assert_eq!(r.header(LAUNCH), None, "{method} {path}");
    r
}

fn start_through(a: &Hub, b: &Hub, text: &str) -> Started {
    let body = create_body(&b.agent, &work_text(&b.c), text);
    a.started(&through(a, "POST", "/api/sessions", Some(&body)), 201)
}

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
    std::thread::sleep(Duration::from_millis(300));
}

fn is_take_over(seen: &Seen) -> bool {
    seen.path.ends_with("/take-over")
}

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

fn talking(id: &str) -> [(&'static str, String, Option<&'static str>, u16); 10] {
    [
        ("PUT", path(id, "model"), Some(r#"{"model":"fast"}"#), 200),
        ("PUT", path(id, "mode"), Some(r#"{"mode":"plan"}"#), 200),
        ("PUT", path(id, "effort"), Some(r#"{"effort":"high"}"#), 200),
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
