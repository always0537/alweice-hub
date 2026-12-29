#![cfg(feature = "test-hooks")]

//! The tools of the outside services (PRD-72) as the agents of the Hub get them.

mod common;

use common::messages::{Hub, hub_with, id};
use hub_services::testing::{FakeService, tool};
use serde_json::{Value, json};

const HUB_TOOLS: [&str; 3] = ["render_html", "list_sessions", "send_message"];
const TURNED_OFF: &str = "The user turned this tool off in Alweice Hub.";

/// A core signed in to a fake Jira with the tools `read` and `write`.
fn hub() -> (Hub, FakeService) {
    let fake = FakeService::start();
    fake.set_tools(["read", "write"].map(tool).to_vec());
    let hub = hub_with(|c| c.services = Some(vec![fake.service()]));
    fake.sign_in(&hub.c, &hub.cookie);
    (hub, fake)
}

fn set(hub: &Hub, tool: &str, setting: &str) {
    let body = json!({ "set": { tool: setting } }).to_string();
    let r = hub.page("PUT", "/api/services/jira/tools", &body);
    assert_eq!(r.status, 200, "{}", r.body);
}

/// The tools of the services the session's agent has, after the Hub's own.
fn service_tools(hub: &Hub, session: &Value) -> Vec<String> {
    let mut tools = hub.tools(session);
    let others = tools.split_off(HUB_TOOLS.len());
    assert_eq!(tools, HUB_TOOLS);
    others
}

#[test]
fn an_agent_uses_a_service() {
    let (hub, fake) = hub();
    let session = hub.start("");
    assert_eq!(service_tools(&hub, &session), ["jira_read", "jira_write"]);
    let args = json!({ "key": "A-1", "fields": ["x", { "y": null }] });
    let answer = hub.tool(&session, "jira_read", args.clone());
    assert_eq!(answer.as_deref(), Ok("done"));
    let calls = fake.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!((calls[0].tool.as_str(), &calls[0].args), ("read", &args));
}

#[test]
fn off_works_at_once() {
    let (hub, fake) = hub();
    let session = hub.start("");
    set(&hub, "read", "off");
    let answer = hub.tool(&session, "jira_read", json!({}));
    assert_eq!(answer.unwrap_err(), TURNED_OFF);
    let r = hub.page("DELETE", "/api/services/jira/sign-in", "{}");
    assert_eq!(r.status, 204, "{}", r.body);
    let answer = hub.tool(&session, "jira_write", json!({}));
    let away =
        "Jira is not connected. Ask the user to connect it in Alweice Hub, Settings, Services.";
    assert_eq!(answer.unwrap_err(), away);
    assert!(fake.calls().is_empty());
}

#[test]
fn a_new_tool_needs_a_new_start() {
    let (hub, fake) = hub();
    set(&hub, "write", "off");
    let session = hub.start("");
    set(&hub, "write", "allow");
    assert_eq!(service_tools(&hub, &session), ["jira_read"]);
    let answer = hub.tool(&session, "jira_write", json!({}));
    assert_eq!(answer.unwrap_err(), "Unknown tool: jira_write");
    assert!(fake.calls().is_empty());

    hub.end(&session);
    hub.script(json!({}), json!({}), &[&session]);
    let r = hub.post(&session, "resume", "{}");
    assert_eq!(r.status, 200, "{}: {}", id(&session), r.body);
    assert_eq!(service_tools(&hub, &session), ["jira_read", "jira_write"]);
    let answer = hub.tool(&session, "jira_write", json!({}));
    assert_eq!(answer.as_deref(), Ok("done"));
}

#[test]
fn a_session_of_another_hub_gets_none() {
    let (hub, fake) = hub();
    let (session, _) = hub.start_launched();
    assert_eq!(hub.tools(&session), HUB_TOOLS);
    let answer = hub.tool(&session, "jira_read", json!({}));
    assert_eq!(answer.unwrap_err(), "Unknown tool: jira_read");
    assert!(fake.calls().is_empty());
}

#[test]
fn other_tools_go_on() {
    let (hub, fake) = hub();
    let session = hub.start("");
    fake.close();
    let answer = hub.tool(&session, "jira_read", json!({})).unwrap_err();
    assert!(answer.starts_with("Could not reach Jira: "), "{answer}");
    let list = hub.tool(&session, "list_sessions", json!({})).unwrap();
    assert!(list.contains(id(&session)), "{list}");
}
