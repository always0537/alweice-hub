//! A core as the remote end of another Hub's relay (DESIGN-34 C1): every notice goes on the
//! bus as `session.notice`. "No notice" is shown with a separator: after what must give
//! nothing, a new session that ends well, whose notice is the next one on the socket.

#![cfg(feature = "test-hooks")]

mod common;

use common::live::{
    self, add_agent, create, ev, list, on_prompt, request, send, turn_done, write_script,
};
use common::{Socket, TestCore, next, try_connect};
use serde_json::{Value, json};

/// The CLI's event socket, its `hello` read.
fn cli(c: &TestCore) -> Socket {
    let mut socket = try_connect(c, "since=0", &[("Authorization", &c.bearer())])
        .unwrap_or_else(|e| panic!("{e:?}"));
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

/// The next `session.notice` on the socket.
fn next_notice(socket: &mut Socket) -> Value {
    until(socket, |e| e["type"] == "session.notice")
        .pop()
        .unwrap()
}

/// Starts a session whose turn makes `steps` (each session a new agent id); its id.
fn session(c: &TestCore, agent: &str, steps: Value) -> String {
    write_script(
        c,
        live::live(json!({"agentSessionId": null}), on_prompt(steps)),
    );
    create(c, agent, "Fix login bug")["id"]
        .as_str()
        .unwrap()
        .to_string()
}

/// Starts a session whose turn ends well; its id.
fn done_session(c: &TestCore, agent: &str) -> String {
    session(c, agent, json!([turn_done()]))
}

/// The title `GET /api/sessions` lists for session `id`, `""` for none.
fn listed_title(c: &TestCore, id: &str) -> Value {
    let title = list(c)
        .into_iter()
        .find(|s| s["id"] == id)
        .unwrap_or_else(|| panic!("{id} is not listed"))["title"]
        .clone();
    if title.is_null() { json!("") } else { title }
}

/// Checks that `notice` is the `session.notice` of `kind` about `id`.
fn assert_notice(c: &TestCore, notice: &Value, kind: &str, id: &str) {
    assert!(notice["seq"].as_u64().unwrap() > 0, "{notice}");
    assert_eq!(
        notice,
        &json!({"machine": "local", "seq": notice["seq"], "type": "session.notice",
                "session": id, "data": {"kind": kind, "title": listed_title(c, id)}})
    );
}

#[test]
fn each_notice_is_an_event() {
    let c = live::core();
    let agent = add_agent(&c, None, "Work");
    let mut socket = cli(&c);

    let done = done_session(&c, &agent);
    let notice = next_notice(&mut socket);
    assert_notice(&c, &notice, "done", &done);

    let waiting = session(&c, &agent, json!([request("r1")]));
    let second = next_notice(&mut socket);
    assert_notice(&c, &second, "needs_you", &waiting);
    assert!(second["seq"].as_u64() > notice["seq"].as_u64());

    let error = ev("turn_ended", json!({"reason": "error", "message": "boom"}));
    let failed = session(&c, &agent, json!([error]));
    assert_notice(&c, &next_notice(&mut socket), "failed", &failed);
}

#[test]
fn no_notice_no_event() {
    let c = live::core();
    let agent = add_agent(&c, None, "Work");
    let mut socket = cli(&c);

    // A second request while the first is open: waiting already.
    let waiting = session(&c, &agent, json!([request("r1"), request("r2")]));
    let is_second = |e: &Value| {
        e["type"] == "session.request"
            && e["data"]["requestId"]
                .as_str()
                .is_some_and(|r| r.ends_with("r2"))
    };
    // The notice comes after the title is read: the second request may be on the socket first.
    let before = until(&mut socket, |e| e["type"] == "session.notice");
    assert_notice(&c, before.last().unwrap(), "needs_you", &waiting);
    if !before.iter().any(is_second) {
        until(&mut socket, is_second);
    }
    let separator = done_session(&c, &agent);
    assert_eq!(next_notice(&mut socket)["session"], separator);

    // A turn the user interrupts.
    let long = session(&c, &agent, json!([live::delay(1_000_000)]));
    until(&mut socket, |e| {
        e["type"] == "session.turn_started" && e["session"] == long
    });
    let r = send(
        &c,
        "POST",
        &format!("/api/sessions/{long}/interrupt"),
        Some("{}"),
    );
    assert_eq!(r.status, 202, "{}", r.body);
    let ended = until(&mut socket, |e| {
        e["type"] == "session.turn_ended" && e["session"] == long
    });
    assert_eq!(
        ended.last().unwrap()["data"]["reason"],
        "interrupted",
        "{ended:?}"
    );
    let separator = done_session(&c, &agent);
    assert_eq!(next_notice(&mut socket)["session"], separator);
}
