#![cfg(feature = "test-hooks")]

mod common;

use common::messages::Hub;
use common::services::{hub_with_jira, service_tools};
use hub_services::testing::FakeService;
use serde_json::json;

fn hub() -> (Hub, FakeService) {
    hub_with_jira(|_| {})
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
