//! A core as the remote end of another Hub's relay (DESIGN-34 C1): every notice goes on the
//! bus as `session.notice`; a socket with the token and `relay=1` counts as a relay, and its
//! `viewers` message holds a browser for the quota service; while a relay is there (and for the
//! grace after the last one, `TestCore::relay_grace`) this core pushes none of its own notices.
//! A relay answering no ping is closed. The push services are the fakes of `common::push`.
//! "No notice" is shown with a separator: after what must give nothing, a new session that
//! ends well, whose notice is the next one on the socket. What the quota service must not read
//! is watched for a while ([`QUIET`]): no later event is sure to come to tell it apart.

#![cfg(feature = "test-hooks")]

mod common;

use std::time::Duration;

use common::live::{self, add_agent, ev, request, send, wait_until};
use common::push::{
    PushService, done_session, kind_and_session, listed_title, page_session, session, turned_on,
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

fn say(socket: &mut Socket, text: &str) {
    socket.send(Message::Text(text.into())).unwrap();
}

fn viewers(socket: &mut Socket, n: u64) {
    say(
        socket,
        &json!({"type": "viewers", "browsers": n}).to_string(),
    );
}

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

/// The title of session `id` as a notice gives it: the listed one, `""` for none.
fn title(c: &TestCore, id: &str) -> Value {
    let title = listed_title(c, id);
    if title.is_null() { json!("") } else { title }
}

/// The `owner` `GET /api/sessions` gives for session `id`.
fn owner(c: &TestCore, id: &str) -> Value {
    live::list(c)
        .into_iter()
        .find(|s| s["id"] == id)
        .unwrap_or_else(|| panic!("{id} is not listed"))["owner"]
        .clone()
}

/// Checks that `notice` is the `session.notice` of `kind` about `id`, which still has the owner
/// it had then.
fn assert_notice(c: &TestCore, notice: &Value, kind: &str, id: &str) {
    assert!(notice["seq"].as_u64().unwrap() > 0, "{notice}");
    assert_eq!(
        notice,
        &json!({"machine": "local", "seq": notice["seq"], "type": "session.notice",
                "session": id,
                "data": {"kind": kind, "title": title(c, id), "owner": owner(c, id)}})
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
fn a_notice_says_whose_the_session_was_then() {
    let c = live::core();
    let cookie = sign_in(&c);
    let agent = add_agent(&c, None, "Work");
    let mut socket = cli(&c);
    let error = ev("turn_ended", json!({"reason": "error", "message": "boom"}));

    let id = page_session(&c, &cookie, &agent, json!([error]));
    let own = next_notice(&mut socket);
    assert_notice(&c, &own, "failed", &id);
    assert_eq!(own["data"]["owner"], "self");

    // Another Hub takes it over, and it fails again.
    let r = send(
        &c,
        "POST",
        &format!("/api/sessions/{id}/take-over"),
        Some("{}"),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    let taken = r.json()["owner"].clone();
    assert_ne!(taken, "self");
    let r = send(
        &c,
        "POST",
        &format!("/api/sessions/{id}/prompts"),
        Some(r#"{"text":"again"}"#),
    );
    assert_eq!(r.status, 202, "{}", r.body);
    let others = next_notice(&mut socket);
    assert_notice(&c, &others, "failed", &id);
    assert_eq!(others["data"]["owner"], taken);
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

/// What a push says, decrypted by `browser`: its kind, session and title.
fn pushed(got: &common::push::Got, browser: &hub_core::push_testing::TestBrowser) -> Value {
    let payload = got.payload(browser);
    json!([payload["kind"], payload["session"], payload["title"]])
}

#[test]
fn a_relay_pushes_instead_and_the_grace_holds() {
    let grace = Duration::from_secs(2);
    let c = live::core_with(|c| c.relay_grace = Some(grace));
    let service = PushService::start();
    let (_, browser) = turned_on(&c, &service, "a");
    let agent = add_agent(&c, None, "Work");
    let mut socket = relay(&c);

    // A relay is there: the event goes out, the push does not.
    let x = done_session(&c, &agent);
    assert_eq!(next_notice(&mut socket)["session"], x);

    // In the grace: held until it ends, then the first push the service gets.
    let closed = std::time::Instant::now();
    close(socket);
    let y = done_session(&c, &agent);
    let got = service.next();
    assert_eq!(kind_and_session(&got, &browser), ("done".to_string(), y));
    assert!(got.at >= closed + grace, "{:?}", got.at - closed);
}

#[test]
fn a_relay_back_in_the_grace_takes_over() {
    let c = quota_core(|c| c.relay_grace = Some(Duration::from_secs(10)));
    let agent = add_agent(&c, None, "work");
    write_quotas(&c, json!({ &agent: {"quota": quota(1500)} }));
    first_session(&c, &agent);
    let service = PushService::start();
    let (_, browser) = turned_on(&c, &service, "a");
    let mut socket = relay(&c);
    viewers(&mut socket, 1);
    let connected = vec![format!("quota {agent} claude connect ok")];
    assert_eq!(wait_lines(&c, 1), connected);

    // Gone; within the 10 seconds a notice is held and a new relay comes.
    close(socket);
    let x = done_session(&c, &agent);
    let mut socket = relay(&c);
    // The browser moved to it: never 0, so not read again. A fixed wait: nothing would come.
    assert_eq!(c.browsers(), 1);
    std::thread::sleep(QUIET);
    assert_eq!(c.browsers(), 1);
    assert_eq!(quota_lines(&c), connected);
    viewers(&mut socket, 0);
    wait_count("browsers", 0, || c.browsers());

    // X was dropped: the first push is Z, held in the next grace.
    close(socket);
    let z = done_session(&c, &agent);
    let got = service.next();
    assert_eq!(kind_and_session(&got, &browser), ("done".to_string(), z));
    assert_ne!(got.payload(&browser)["session"], x);
}

#[test]
fn past_the_grace_this_core_pushes_and_lets_go() {
    let c = quota_core(|c| {
        c.relay_grace = Some(Duration::from_secs(10));
        c.quota_idle = Some(IDLE);
    });
    let agent = add_agent(&c, None, "work");
    write_quotas(&c, json!({ &agent: {"quota": quota(1500)} }));
    first_session(&c, &agent);
    let service = PushService::start();
    let (_, browser) = turned_on(&c, &service, "a");
    let mut socket = relay(&c);
    viewers(&mut socket, 1);
    wait_lines(&c, 1);

    close(socket);
    let a = done_session(&c, &agent);
    let b = done_session(&c, &agent);
    // Each push is sent on its own: they may come in either order.
    let mut got = vec![
        pushed(&service.next(), &browser),
        pushed(&service.next(), &browser),
    ];
    got.sort_by_key(|p| p[1].as_str().unwrap().to_string());
    let mut expected = vec![
        json!(["done", a, title(&c, &a)]),
        json!(["done", b, title(&c, &b)]),
    ];
    expected.sort_by_key(|p| p[1].as_str().unwrap().to_string());
    assert_eq!(got, expected);

    // The browser is let go: no idle read after that (one that had started may end).
    wait_count("browsers", 0, || c.browsers());
    std::thread::sleep(IDLE);
    let before = idle_lines(&c);
    // A fixed wait: what is checked is that no line comes.
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(idle_lines(&c), before, "{:?}", quota_lines(&c));
}

/// Whether the core's log has a line ending in `text`.
fn logged(c: &TestCore, text: &str) -> bool {
    std::fs::read_to_string(c.data_dir().join("logs").join("core.log"))
        .unwrap_or_default()
        .lines()
        .any(|l| l.ends_with(text))
}

/// A core pinging every 100 ms and closing a relay after 500 ms with no pong.
fn pinging_core() -> TestCore {
    live::core_with(|c| {
        c.events_ping = Some(Duration::from_millis(100));
        c.relay_pong_timeout = Some(Duration::from_millis(500));
    })
}

#[test]
fn a_relay_answering_no_ping_is_closed() {
    let c = pinging_core();
    let mut socket = relay(&c);
    // Not read, so no ping is answered.
    wait_until("the pong timeout", || {
        logged(&c, hub_core::events::RELAY_PONG_TIMEOUT_LOG)
    });
    loop {
        match common::read_message(&mut socket) {
            Ok(Message::Close(frame)) => {
                assert_eq!(frame.map(|f| u16::from(f.code)), Some(1001));
                break;
            }
            Ok(_) => {}
            // The core gave up waiting for the answer to its close.
            Err(_) => break,
        }
    }
    wait_count("relays", 0, || c.relays());
}

#[test]
fn a_relay_answering_pings_stays() {
    let c = pinging_core();
    let mut socket = relay(&c);
    // Reading answers each ping.
    let start = std::time::Instant::now();
    while start.elapsed() < Duration::from_secs(2) {
        if let Message::Close(frame) = common::read_message(&mut socket).unwrap() {
            panic!("closed: {frame:?}");
        }
    }
    assert_eq!(c.relays(), 1);
    assert!(!logged(&c, hub_core::events::RELAY_PONG_TIMEOUT_LOG));
}

#[test]
fn a_browser_is_not_checked_for_pongs() {
    let c = pinging_core();
    let _socket = browser(&c);
    // Not read: what is checked is that nothing closes it meanwhile.
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(c.browsers(), 1);
    assert!(!logged(&c, hub_core::events::RELAY_PONG_TIMEOUT_LOG));
}
