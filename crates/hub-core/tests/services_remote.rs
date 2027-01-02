#![cfg(feature = "test-hooks")]

mod common;

use std::fs;

use common::live::{create_body, log_path, wait_until, work_text};
use common::machines::{browser, connect_to};
use common::messages::{Hub, hub, id};
use common::quota::until;
use common::services::{
    Call, asked, give, hub_with_jira, path, questions, repo, service_tools, set, switch, tool_list,
};
use common::{Socket, TestCore, files_under, origin, sha256, try_connect};
use hub_services::testing::{FakeService, Reply, Step, state_of};
use serde_json::{Value, json};

const NONE: [&str; 0] = [];
const TOOLS: [&str; 2] = ["jira_read", "jira_write"];
const NOT_CONNECTED: &str =
    "Jira is not connected. Ask the user to connect it in Alweice Hub, Settings, Services.";
const OFF_HERE: &str = "The user turned Jira off for this session in Alweice Hub.";

struct World {
    a: Hub,
    b: Hub,
    jira: FakeService,
}

fn world() -> World {
    let (a, jira) = hub_with_jira(|_| {});
    let b = hub();
    connect_to(&a.c, "b", &b.c);
    let world = World { a, b, jira };
    world.wait_relays(1);
    world
}

impl World {
    fn start(&self, text: &str) -> Value {
        self.start_in(&self.b.agent, &work_text(&self.b.c), text)
    }

    fn start_in(&self, agent: &str, cwd: &str, text: &str) -> Value {
        let body = create_body(agent, cwd, text);
        let r = self.a.page("POST", "/api/machines/b/api/sessions", &body);
        assert_eq!(r.status, 201, "{}", r.body);
        r.json()
    }

    fn wait_relays(&self, n: usize) {
        wait_until("the relays", || self.b.c.relays() == n);
    }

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

fn log(c: &TestCore) -> String {
    fs::read_to_string(c.data_dir().join("logs/core.log")).unwrap_or_default()
}

fn relay(hub: &Hub) -> Socket {
    let auth = hub.c.bearer();
    let headers = [("Authorization", auth.as_str())];
    try_connect(&hub.c, "since=0&relay=1", &headers).unwrap_or_else(|e| panic!("{e:?}"))
}

fn request(relay: &mut Socket) -> String {
    let told = until(relay, |e| e["type"] == "hub.request");
    let id = &told.last().unwrap()["data"]["id"];
    id.as_str().unwrap().to_string()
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

fn page(hub: &Hub) -> Socket {
    let origin = origin(&hub.c);
    let headers = [("Cookie", hub.cookie.as_str()), ("Origin", origin.as_str())];
    try_connect(&hub.c, "since=0&m=", &headers).unwrap_or_else(|e| panic!("{e:?}"))
}

fn is_in(dir: &std::path::Path, text: &str) -> bool {
    let has = |file: std::path::PathBuf| {
        let bytes = fs::read(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
        bytes
            .windows(text.len())
            .any(|part| part == text.as_bytes())
    };
    files_under(dir).into_iter().any(has)
}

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

    let [sign_in, connect] = ["sign-in", "connect"].map(|rest| path(&w.a, rest));
    ask(&w.a, "DELETE", &sign_in, None);
    let r = ask(&w.a, "POST", &connect, Some("{}"));
    let url = r.json()["url"].as_str().unwrap().to_string();
    let back = json!({"state": state_of(&url), "code": w.jira.authorize(&url)}).to_string();
    ask(&w.a, "POST", "/api/services/callback", Some(&back));
    wait_until("the tools", || {
        let r = browser(&w.a.c, &w.a.cookie, "GET", "/api/services", None);
        r.json()["services"][0]["accounts"][0]["listedAt"].is_i64()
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
    ask(&w.a, "DELETE", &sign_in, None);
    assert_eq!(read(&w.b, &x), err(NOT_CONNECTED));
    let revoked = || {
        w.jira
            .seen(Step::Revoke)
            .iter()
            .any(|seen| seen.body["token"] == *renewed)
    };
    wait_until("the revocation", revoked);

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
    // SQLite moves its WAL into the database file at the last close, so the search sees all of it.
    w.b.c.stop();
    let secrets = w.jira.secrets();
    assert!(secrets.len() >= 10, "{}", secrets.len());
    let theirs = w.b.c.dir.path();
    assert!(is_in(theirs, id(&x)));
    for secret in secrets {
        assert!(!said.contains(&secret), "{secret} was said");
        assert!(!is_in(theirs, &secret), "{secret} is in a file of B's");
    }
}
