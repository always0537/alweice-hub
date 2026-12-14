//! A core as the remote end of another Hub's relay (DESIGN-34 C1): every notice goes on the
//! bus as `session.notice`; a socket with the token and `relay=1` counts as a relay, and its
//! `viewers` message holds a browser for the quota service. "No notice" is shown with a
//! separator: after what must give nothing, a new session that ends well, whose notice is the
//! next one on the socket. What the quota service must not read is watched for a while
//! ([`QUIET`]): no later event is sure to come to tell it apart.

#![cfg(feature = "test-hooks")]

mod common;

use std::time::Duration;

use common::live::{
    self, add_agent, create, ev, list, on_prompt, request, send, turn_done, wait_until,
    write_script,
};
use common::quota::{
    IDLE, QUIET, browser, cli, close, first_session, idle_lines, quota, quota_core, quota_lines,
    until, wait_lines, write_quotas,
};
use common::{Socket, TestCore, next, origin, sign_in, try_connect};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

/// Another Hub's relay: the token and `relay=1`; its `hello` read.
fn relay(c: &TestCore) -> Socket {
    let mut socket = try_connect(c, "since=0&relay=1", &[("Authorization", &c.bearer())])
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(next(&mut socket)["type"], "hello");
    socket
}

/// Sends `text` as a text message.
fn say(socket: &mut Socket, text: &str) {
    socket.send(Message::Text(text.into())).unwrap();
}

/// Sends `{"type":"viewers","browsers":n}`.
fn viewers(socket: &mut Socket, n: u64) {
    say(
        socket,
        &json!({"type": "viewers", "browsers": n}).to_string(),
    );
}

/// Waits until `count` gives `n`.
fn wait_count(what: &str, n: usize, count: impl Fn() -> usize) {
    wait_until(&format!("{what} to be {n}"), || count() == n);
}

/// The `connect` lines of the quota log.
fn connect_lines(c: &TestCore) -> Vec<String> {
    quota_lines(c)
        .into_iter()
        .filter(|l| l.split(' ').nth(3) == Some("connect"))
        .collect()
}

/// A quota core with an agent whose quota the script gives, and a session of it; its id.
fn agent_core(configure: impl FnOnce(&mut TestCore)) -> (TestCore, String) {
    let c = quota_core(configure);
    let agent = add_agent(&c, None, "work");
    write_quotas(&c, json!({ &agent: {"quota": quota(1500)} }));
    first_session(&c, &agent);
    (c, agent)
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

#[test]
fn a_relay_counts_while_it_is_open() {
    let c = live::core();
    // Counted before the upgrade is answered.
    let socket = relay(&c);
    assert_eq!(c.relays(), 1);
    assert_eq!(c.browsers(), 0);
    let second = relay(&c);
    assert_eq!(c.relays(), 2);
    close(socket);
    wait_count("relays", 1, || c.relays());
    close(second);
    wait_count("relays", 0, || c.relays());

    // A browser saying `relay=1` is a browser.
    let cookie = sign_in(&c);
    let origin = origin(&c);
    let headers = [("Cookie", cookie.as_str()), ("Origin", origin.as_str())];
    let _browser = try_connect(&c, "since=0&relay=1", &headers).unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(c.browsers(), 1);
    assert_eq!(c.relays(), 0);

    // Only `relay=1`.
    let bearer = c.bearer();
    let mut open = Vec::new();
    for query in [
        "since=0",
        "since=0&relay=0",
        "since=0&relay=true",
        "since=0&relay=",
    ] {
        let socket = try_connect(&c, query, &[("Authorization", &bearer)])
            .unwrap_or_else(|e| panic!("{query}: {e:?}"));
        assert_eq!(c.relays(), 0, "{query}");
        open.push(socket);
    }
    assert_eq!(c.browsers(), 1);
}

#[test]
fn viewers_hold_a_browser_for_the_quota_service() {
    let (c, agent) = agent_core(|c| c.quota_idle = Some(IDLE));
    let connected = vec![format!("quota {agent} claude connect ok")];
    let mut socket = relay(&c);
    assert!(quota_lines(&c).is_empty(), "{:?}", quota_lines(&c));

    // Read as when a browser connects.
    viewers(&mut socket, 1);
    wait_lines(&c, 1);
    assert_eq!(connect_lines(&c), connected);
    assert_eq!(c.browsers(), 1);

    // More is still the one browser: not read again. A fixed wait: nothing would come.
    viewers(&mut socket, 2);
    std::thread::sleep(QUIET);
    assert_eq!(c.browsers(), 1);
    assert_eq!(connect_lines(&c), connected);

    // None: let go, and no idle read after that (one that had started may end).
    viewers(&mut socket, 0);
    wait_count("browsers", 0, || c.browsers());
    std::thread::sleep(IDLE);
    let before = idle_lines(&c);
    // A fixed wait: what is checked is that no line comes.
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(idle_lines(&c), before, "{:?}", quota_lines(&c));
    assert_eq!(connect_lines(&c), connected);
}

#[test]
fn viewers_of_another_shape_are_dropped() {
    let (c, agent) = agent_core(|_| {});
    let mut socket = relay(&c);
    for text in [
        r#"{"type":"viewers","browsers":-1}"#,
        r#"{"type":"viewers","browsers":"1"}"#,
        r#"{"type":"viewers","browsers":1.5}"#,
        r#"{"type":"viewers"}"#,
        "not json",
        r#"{"type":"other"}"#,
    ] {
        say(&mut socket, text);
    }
    assert!(quota_lines(&c).is_empty(), "{:?}", quota_lines(&c));
    // The separator: the socket is still open, and the first read comes from this one.
    viewers(&mut socket, 1);
    assert_eq!(
        wait_lines(&c, 1),
        [format!("quota {agent} claude connect ok")]
    );
    assert_eq!(c.browsers(), 1);
    assert_eq!(c.relays(), 1);
}

#[test]
fn viewers_from_others_are_dropped() {
    let (c, agent) = agent_core(|_| {});
    let mut socket = cli(&c);
    viewers(&mut socket, 1);
    // A fixed wait: what is checked is that no read comes.
    std::thread::sleep(QUIET);
    assert_eq!(c.browsers(), 0);
    assert!(quota_lines(&c).is_empty(), "{:?}", quota_lines(&c));

    // A browser counts as itself: read once as it connects, not again for `viewers`.
    let mut socket = browser(&c);
    let connected = vec![format!("quota {agent} claude connect ok")];
    assert_eq!(wait_lines(&c, 1), connected);
    viewers(&mut socket, 1);
    std::thread::sleep(QUIET);
    assert_eq!(c.browsers(), 1);
    assert_eq!(quota_lines(&c), connected);
}
