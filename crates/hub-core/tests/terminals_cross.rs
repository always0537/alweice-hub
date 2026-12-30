#![cfg(feature = "test-hooks")]

mod common;

use common::live::work_text;
use common::messages::hub;
use serde_json::json;

#[test]
fn agents_do_not_see_terminals() {
    let hub = hub();
    let me = hub.start("");
    let other = hub.start("");
    let body = json!({ "shell": "cmd", "cwd": work_text(&hub.c) }).to_string();
    let r = hub.page("POST", "/api/terminals", &body);
    assert_eq!(r.status, 201, "{}", r.body);
    let terminal = r.json();

    let list = hub.tool(&me, "list_sessions", json!({})).unwrap();
    assert!(list.contains(other["id"].as_str().unwrap()), "{list}");
    assert!(!list.contains(terminal["id"].as_str().unwrap()), "{list}");
    let refused = "Not delivered: no such session in list_sessions.";
    assert_eq!(hub.send(&me, &terminal, "dir\r"), Err(refused.to_string()));
    assert_eq!(hub.c.pty.opened()[0].written(), b"");
}
