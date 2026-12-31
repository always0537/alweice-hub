#![cfg(feature = "test-hooks")]

mod common;

use common::live::{self, add_agent, ev, send};
use common::push::{listed_title, page_session};
use common::quota::{
    QUIET, browser, cli, first_session, quota, quota_core, quota_lines, until, wait_lines,
    write_quotas,
};
use common::{Socket, TestCore, sign_in};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

fn say(socket: &mut Socket, text: &str) {
    socket.send(Message::Text(text.into())).unwrap();
}

fn viewers(socket: &mut Socket, n: u64) {
    say(
        socket,
        &json!({"type": "viewers", "browsers": n}).to_string(),
    );
}

fn agent_core(configure: impl FnOnce(&mut TestCore)) -> (TestCore, String) {
    let c = quota_core(configure);
    let agent = add_agent(&c, None, "work");
    write_quotas(&c, json!({ &agent: {"quota": quota(1500)} }));
    first_session(&c, &agent);
    (c, agent)
}

fn next_notice(socket: &mut Socket) -> Value {
    until(socket, |e| e["type"] == "session.notice")
        .pop()
        .unwrap()
}

fn title(c: &TestCore, id: &str) -> Value {
    let title = listed_title(c, id);
    if title.is_null() { json!("") } else { title }
}

fn owner(c: &TestCore, id: &str) -> Value {
    live::list(c)
        .into_iter()
        .find(|s| s["id"] == id)
        .unwrap_or_else(|| panic!("{id} is not listed"))["owner"]
        .clone()
}

fn assert_notice(c: &TestCore, notice: &Value, kind: &str, id: &str) {
    assert!(notice["seq"].as_u64().unwrap() > 0, "{notice}");
    assert_eq!(
        notice,
        &json!({"machine": "local", "seq": notice["seq"], "type": "session.notice",
                "session": id,
                "data": {"kind": kind, "title": title(c, id), "owner": owner(c, id),
                         "byUser": true}})
    );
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
fn viewers_from_others_are_dropped() {
    let (c, agent) = agent_core(|_| {});
    let mut socket = cli(&c);
    viewers(&mut socket, 1);
    std::thread::sleep(QUIET);
    assert_eq!(c.browsers(), 0);
    assert!(quota_lines(&c).is_empty(), "{:?}", quota_lines(&c));

    let mut socket = browser(&c);
    let connected = vec![format!("quota {agent} claude connect ok")];
    assert_eq!(wait_lines(&c, 1), connected);
    viewers(&mut socket, 1);
    std::thread::sleep(QUIET);
    assert_eq!(c.browsers(), 1);
    assert_eq!(quota_lines(&c), connected);
}
