//! `GET /api/quotas` and `agent.quota` over real HTTP (DESIGN-17 I3, I5). Every agent's
//! sessions run on the script driver (`TestCore::session_script`); nothing here reads a real
//! quota: the only source is the windows a scripted turn brings.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::net::TcpStream;
use std::time::Duration;

use common::live::*;
use common::{Socket, TestCore, next};
use hub_core::clock::Clock;
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;

/// Another id for a new session of an agent that used [`AS`] already.
const S1: &str = "8f1c2a4e-0000-4000-8000-000000000001";

/// `/api/events?since=0` with the CLI's token, its `hello` read.
fn connect(c: &TestCore) -> Socket {
    let url = format!("ws://127.0.0.1:{}/api/events?since=0", c.port);
    let mut request = url.into_client_request().unwrap();
    request
        .headers_mut()
        .insert("Authorization", HeaderValue::from_str(&c.bearer()).unwrap());
    let stream = TcpStream::connect(("127.0.0.1", c.port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    let (mut socket, _) = tungstenite::client::client(request, stream).unwrap();
    assert_eq!(next(&mut socket)["type"], "hello");
    socket
}

/// The messages up to and including the first for which `pick` holds.
fn until(socket: &mut Socket, pick: impl Fn(&Value) -> bool) -> Vec<Value> {
    let mut seen = Vec::new();
    loop {
        let event = next(socket);
        let done = pick(&event);
        seen.push(event);
        if done {
            return seen;
        }
    }
}

/// Reads on until `events` holds a `session.turn_ended` from `from` on (the service sends
/// `agent.quota` in its own time: before or after the end of the turn).
fn turn_over(socket: &mut Socket, events: &mut Vec<Value>, from: usize) {
    if !events[from..]
        .iter()
        .any(|e| e["type"] == "session.turn_ended")
    {
        events.extend(until(socket, |e| e["type"] == "session.turn_ended"));
    }
}

fn of_type<'a>(events: &'a [Value], kind: &str) -> Vec<&'a Value> {
    events.iter().filter(|e| e["type"] == kind).collect()
}

/// A turn's quota event (I1) with a 5h window used `used_bp`.
fn quota_5h(used_bp: u64) -> Value {
    ev(
        "quota",
        json!({"windows": [{"id": "5h", "label": "5h", "usedBp": used_bp, "resetsAt": 1_796_979_600}]}),
    )
}

/// A script whose prompt `one` brings a quota (5h at 2400) twice in one turn, and any other
/// prompt only ends its turn.
fn quota_script(agent_session_id: &str) -> Value {
    live(
        json!({ "agentSessionId": agent_session_id }),
        json!({"prompts": [
            {"match": "one", "steps": [quota_5h(2400), quota_5h(2400), turn_done()]},
            {"steps": [turn_done()]},
        ]}),
    )
}

/// The quota of a turn that brought 5h at `used_bp`.
fn main_5h(used_bp: u64) -> Value {
    json!({"groups": [{"id": "main", "label": null, "title": null, "windows": [
        {"id": "5h", "label": "5h", "usedBp": used_bp, "resetsAt": 1_796_979_600}
    ]}]})
}

/// Makes `~/<folder>` a signed-in Claude Code folder.
fn sign_in(c: &TestCore, folder: &str) {
    let dir = c.home().join(folder);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(".credentials.json"), "").unwrap();
}

/// `GET /api/quotas`.
fn quotas(c: &TestCore) -> Value {
    let r = get(c, "/api/quotas");
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()
}

/// The entry of `agent_id` in `GET /api/quotas`, if any.
fn entry(c: &TestCore, agent_id: &str) -> Option<Value> {
    quotas(c)["quotas"]
        .as_array()
        .unwrap()
        .iter()
        .find(|q| q["agentId"] == agent_id)
        .cloned()
}

fn empty(agent_id: &str) -> Value {
    json!({"agentId": agent_id, "quota": null, "updatedAt": null, "error": null})
}

fn core_log(c: &TestCore) -> String {
    fs::read_to_string(c.data_dir().join("logs").join("core.log")).unwrap_or_default()
}

fn prompt(c: &TestCore, session: &Value, text: &str) {
    let path = format!("/api/sessions/{}/prompts", session["id"].as_str().unwrap());
    let r = send(c, "POST", &path, Some(&json!({ "text": text }).to_string()));
    assert_eq!(r.status, 202, "{}", r.body);
}

#[test]
fn quotas_need_sign_in() {
    let c = core();
    let r = c.req("GET", "/api/quotas", &[], None);
    assert_eq!(r.status, 401, "{}", r.body);
    assert_eq!(r.code(), "UNAUTHORIZED");
    // The same body as any other `/api/*` read.
    let other = c.req("GET", "/api/sessions", &[], None);
    assert_eq!(r.body, other.body);

    let body = quotas(&c);
    assert_eq!(body["quotas"], json!([]));
    assert!(body["seq"].is_u64(), "{body}");
}

#[test]
fn quotas_list_agents_with_sessions() {
    let c = core_with(|c| {
        write_script(c, quota_script(AS));
        sign_in(c, ".claude-two");
        sign_in(c, ".claude-three");
    });
    let a = add_agent(&c, None, "work");
    let b = add_agent(&c, Some("~/.claude-two"), "two");
    let idle = add_agent(&c, Some("~/.claude-three"), "three");

    create(&c, &a, "plain");
    wait_until("the first agent", || entry(&c, &a).is_some());
    let body = quotas(&c);
    assert_eq!(body["quotas"], json!([empty(&a)]), "{body}");
    assert!(body["seq"].is_u64(), "{body}");

    create(&c, &b, "plain");
    wait_until("the second agent", || entry(&c, &b).is_some());
    let mut ids = [a.clone(), b.clone()];
    ids.sort();
    let expected: Vec<Value> = ids.iter().map(|id| empty(id)).collect();
    let body = quotas(&c);
    assert_eq!(body["quotas"], json!(expected), "{body}");
    // An agent without a session is not listed.
    assert!(entry(&c, &idle).is_none());
}

#[test]
fn turn_quota_updates_the_agent() {
    let c = core_with(|c| write_script(c, quota_script(AS)));
    let agent = add_agent(&c, None, "work");
    let mut socket = connect(&c);

    let session = create(&c, &agent, "one");
    let mut events = until(&mut socket, |e| e["type"] == "agent.quota");
    let sent = events.last().unwrap().clone();
    assert_eq!(sent["session"], Value::Null, "{sent}");
    assert_eq!(sent["machine"], "local", "{sent}");
    let view = json!({"agentId": agent, "quota": main_5h(2400), "updatedAt": c.clock.now(),
                      "error": null});
    assert_eq!(sent["data"], view, "{sent}");
    let body = quotas(&c);
    assert_eq!(body["quotas"], json!([view]), "{body}");
    assert!(body["seq"].as_u64().unwrap() >= sent["seq"].as_u64().unwrap());
    turn_over(&mut socket, &mut events, 0);

    // The same windows five seconds later: sent again, with the new time.
    c.clock.advance(5);
    prompt(&c, &session, "one");
    let from = events.len();
    events.extend(until(&mut socket, |e| {
        e["type"] == "agent.quota" && e["data"]["updatedAt"] == c.clock.now()
    }));
    turn_over(&mut socket, &mut events, from);
    // The second window of each turn changed nothing: one message per turn. The service
    // takes the windows in order, so any of the first turn would have come before the last.
    let sent = of_type(&events, "agent.quota");
    assert_eq!(sent.len(), 2, "{events:?}");
    assert_eq!(sent[1]["data"]["updatedAt"], json!(c.clock.now()));
    assert_eq!(sent[1]["data"]["quota"], main_5h(2400));
    assert!(of_type(&events, "session.quota").is_empty(), "{events:?}");
    // The windows of a turn are not logged.
    assert!(
        !core_log(&c).lines().any(|l| l.contains(" INFO quota ")),
        "{}",
        core_log(&c)
    );
}

#[test]
fn turn_quota_updates_only_its_agent() {
    let c = core_with(|c| {
        write_script(c, quota_script(AS));
        sign_in(c, ".claude-two");
    });
    let a = add_agent(&c, None, "work");
    let b = add_agent(&c, Some("~/.claude-two"), "two");
    let mut socket = connect(&c);

    // B's session first: its turn brings nothing.
    create(&c, &b, "plain");
    let mut events = until(&mut socket, |e| e["type"] == "session.turn_ended");
    create(&c, &a, "one");
    // The service takes everything in order: anything for B would have come before.
    events.extend(until(&mut socket, |e| e["type"] == "agent.quota"));
    let sent = of_type(&events, "agent.quota");
    assert_eq!(sent.len(), 1, "{events:?}");
    assert_eq!(sent[0]["data"]["agentId"], a.as_str());
    assert_eq!(entry(&c, &b), Some(empty(&b)));
    assert_eq!(entry(&c, &a).unwrap()["quota"], main_5h(2400));
}

#[test]
fn agents_follow_the_session_list() {
    let c = core_with(|c| {
        let mut script = quota_script(AS);
        script["existing"] = json!([{"agentSessionId": AS, "title": "Old", "updatedAt": null}]);
        write_script(c, script);
        sign_in(c, ".claude-two");
    });
    let a = add_agent(&c, None, "work");
    let b = add_agent(&c, Some("~/.claude-two"), "two");
    let mut socket = connect(&c);

    // A session brings a quota.
    let first = create(&c, &a, "one");
    let mut events = until(&mut socket, |e| e["type"] == "agent.quota");
    assert_eq!(entry(&c, &a).unwrap()["quota"], main_5h(2400));

    // Its last session goes: so does the agent, without a message.
    let path = format!("/api/sessions/{}", first["id"].as_str().unwrap());
    assert_eq!(send(&c, "DELETE", &path, None).status, 204);
    wait_until("the agent to go", || entry(&c, &a).is_none());

    // A new session: back, with nothing known.
    let mut script = quota_script(S1);
    script["existing"] = json!([{"agentSessionId": AS, "title": "Old", "updatedAt": null}]);
    write_script(&c, script);
    let second = create(&c, &a, "plain");
    wait_until("the agent to come back", || entry(&c, &a).is_some());
    assert_eq!(entry(&c, &a), Some(empty(&a)));

    // An imported session counts too.
    let body = json!({ "agentId": b, "agentSessionId": AS, "cwd": work_text(&c) }).to_string();
    let r = send(&c, "POST", "/api/sessions/import", Some(&body));
    assert_eq!(r.status, 201, "{}", r.body);
    wait_until("the imported agent", || entry(&c, &b).is_some());
    assert_eq!(entry(&c, &b), Some(empty(&b)));

    // Removing the agent removes its sessions and its entry.
    let r = send(&c, "DELETE", &format!("/api/agents/{b}"), None);
    assert_eq!(r.status, 204, "{}", r.body);
    wait_until("the removed agent to go", || entry(&c, &b).is_none());

    // Nothing was sent for the comings and goings: the next message is the next quota.
    prompt(&c, &second, "one");
    events.extend(until(&mut socket, |e| e["type"] == "agent.quota"));
    let sent = of_type(&events, "agent.quota");
    assert_eq!(sent.len(), 2, "{events:?}");
    assert_eq!(sent[1]["data"]["agentId"], a.as_str());
    assert_eq!(sent[1]["data"]["quota"], main_5h(2400));
}

// ---- held back before extra usage (PRD-58) ----

/// When the 5h window of [`nearly_full`] resets, by the core's clock.
fn reset_of(c: &TestCore) -> i64 {
    c.clock.now() + 3600
}

/// A turn's quota event: 5h used `used_bp`, on an account with extra usage or not.
fn nearly_full(c: &TestCore, used_bp: u64, available: bool) -> Value {
    ev(
        "quota",
        json!({"windows": [{"id": "5h", "label": "5h", "usedBp": used_bp, "resetsAt": reset_of(c)}],
               "extra": {"available": available, "spendingUntil": null}}),
    )
}

/// The script of session `agent_session_id`: its prompt `fill` brings 5h at `used_bp` and never
/// ends its turn; any other ends at once.
fn write_filling(c: &TestCore, agent_session_id: &str, used_bp: u64, available: bool) {
    let steps = json!([nearly_full(c, used_bp, available)]);
    write_script(
        c,
        live(
            json!({ "agentSessionId": agent_session_id }),
            json!({"prompts": [{"match": "fill", "steps": steps}, {"steps": [turn_done()]}]}),
        ),
    );
}

/// An agent's session that has said `plain`, then another whose turn fills the 5h window.
fn idle_and_filling(c: &TestCore, agent: &str) -> (Value, Value) {
    let idle = create(c, agent, "plain");
    write_filling(c, S1, 9600, true);
    (idle, create(c, agent, "fill"))
}

fn session_of(c: &TestCore, id: &Value) -> Value {
    let list = get(c, "/api/sessions").json();
    let sessions = list["sessions"].as_array().unwrap();
    sessions.iter().find(|s| s["id"] == *id).cloned().unwrap()
}

fn try_prompt(c: &TestCore, session: &Value, text: &str) -> (u16, String) {
    let path = format!("/api/sessions/{}/prompts", session["id"].as_str().unwrap());
    let r = send(c, "POST", &path, Some(&json!({ "text": text }).to_string()));
    (
        r.status,
        if r.status < 300 {
            String::new()
        } else {
            r.code()
        },
    )
}

#[test]
fn work_stops_before_extra_usage_until_the_user_lets_it_go_on() {
    let c = core_with(|c| write_filling(c, AS, 9600, true));
    let agent = add_agent(&c, None, "work");
    let (idle, busy) = idle_and_filling(&c, &agent);

    // No browser is connected. The working one ends, and says why; the idle one stays.
    wait_until("the session to end", || {
        session_of(&c, &busy["id"])["state"] == "ended"
    });
    assert_eq!(
        session_of(&c, &busy["id"])["exitReason"],
        "stopped before it uses extra usage"
    );
    assert_eq!(session_of(&c, &idle["id"])["state"], "running");
    assert_eq!(
        entry(&c, &agent).unwrap()["paused"],
        json!({"until": reset_of(&c), "spending": false})
    );

    // Nothing new starts.
    let refused = (409, "QUOTA_PAUSED".to_string());
    assert_eq!(try_prompt(&c, &idle, "plain"), refused);
    let folder = c.home().display().to_string();
    let body = json!({"agentId": agent, "cwd": folder, "text": "plain"}).to_string();
    let r = send(&c, "POST", "/api/sessions", Some(&body));
    assert_eq!((r.status, r.code()), refused);

    // Only a browser may let it go on.
    c.set_password(PASSWORD);
    let path = format!("/api/quotas/{agent}/allow-extra");
    let r = send(&c, "POST", &path, Some("{}"));
    assert_eq!((r.status, r.code().as_str()), (403, "BROWSER_ONLY"));
    let cookie = common::sign_in(&c);
    let origin = common::origin(&c);
    let headers = [
        ("Cookie", cookie.as_str()),
        ("Origin", &origin),
        common::JSON,
    ];
    let r = c.req("POST", &path, &headers, Some("{}"));
    assert_eq!(r.status, 204, "{}", r.body);
    assert_eq!(entry(&c, &agent).unwrap().get("paused"), None);
    assert_eq!(try_prompt(&c, &idle, "plain").0, 202);
    // The same window again stops nothing. The service takes the windows before it stops
    // anything, so once their time is there the check soon after has been made too.
    c.clock.advance(5);
    assert_eq!(try_prompt(&c, &idle, "fill").0, 202);
    wait_until("the window again", || {
        entry(&c, &agent).unwrap()["updatedAt"] == c.clock.now()
    });
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(session_of(&c, &idle["id"])["state"], "running");
}

#[test]
fn a_reset_lets_work_go_on() {
    let c = core_with(|c| write_filling(c, AS, 9600, true));
    let agent = add_agent(&c, None, "work");
    let (idle, _) = idle_and_filling(&c, &agent);
    wait_until("the pause", || {
        entry(&c, &agent).is_some_and(|e| e.get("paused").is_some())
    });
    c.clock.advance(3601);
    assert_eq!(try_prompt(&c, &idle, "plain").0, 202);
}

#[test]
fn an_account_without_extra_usage_goes_on() {
    let c = core_with(|c| write_filling(c, AS, 9900, false));
    let agent = add_agent(&c, None, "work");
    let session = create(&c, &agent, "fill");
    wait_until("the quota", || {
        entry(&c, &agent).is_some_and(|e| e["quota"] != Value::Null)
    });
    // Whatever stops it would follow at once.
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(session_of(&c, &session["id"])["state"], "running");
    assert_eq!(entry(&c, &agent).unwrap().get("paused"), None);
}
