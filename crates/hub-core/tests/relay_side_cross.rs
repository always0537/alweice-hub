#![cfg(feature = "test-hooks")]

mod common;

use common::live::add_agent;
use common::quota::{
    QUIET, browser, cli, first_session, quota, quota_core, quota_lines, wait_lines, write_quotas,
};
use common::{Socket, TestCore};
use serde_json::json;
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
