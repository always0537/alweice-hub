#![cfg(feature = "test-hooks")]

mod common;

use std::time::Duration;

use common::messages::Hub;
use common::services::{Call, asked, hub_with_jira, questions, set};
use hub_services::testing::FakeService;
use serde_json::{Value, json};

const SAID_NO: &str = "The user said no.";

fn hub(tool_wait: Option<Duration>) -> (Hub, FakeService) {
    let (hub, fake) = hub_with_jira(|c| c.tool_wait = tool_wait);
    set(&hub, "read", "ask");
    set(&hub, "write", "ask");
    (hub, fake)
}

fn answer(hub: &Hub, session: &Value, request: &str, option: &str) {
    let body = json!({ "optionId": option }).to_string();
    let r = hub.post(session, &format!("requests/{request}"), &body);
    assert_eq!(r.status, 204, "{}", r.body);
}

fn done() -> Result<String, String> {
    Ok("done".to_string())
}

#[test]
fn ask_first() {
    let (hub, fake) = hub(None);
    let session = hub.start("long");
    let write = |option: &str| {
        let call = Call::start(&hub, &session, "jira_write");
        let request = asked(&hub, &session, 1);
        assert_eq!(hub.listed(&session)["state"], "waiting");
        answer(&hub, &session, &request, option);
        call.outcome()
    };
    assert_eq!(write("deny"), Err(SAID_NO.to_string()));
    assert!(fake.calls().is_empty());
    assert_eq!(write("allow"), done());
    let calls = fake.calls();
    assert_eq!(calls.len(), 1);
    let args = json!({ "key": "A-1" });
    assert_eq!((calls[0].tool.as_str(), &calls[0].args), ("write", &args));

    assert_eq!(write("allow_session"), done());
    let again = Call::start(&hub, &session, "jira_write");
    assert_eq!(again.outcome(), done());
    assert_eq!(fake.calls().len(), 3);

    let other = hub.start("long");
    let call = Call::start(&hub, &other, "jira_write");
    let request = asked(&hub, &other, 1);
    answer(&hub, &other, &request, "deny");
    assert_eq!(call.outcome(), Err(SAID_NO.to_string()));
    assert_eq!(fake.calls().len(), 3);
}

#[test]
fn allowing_the_session_clears_the_others() {
    let (hub, fake) = hub(None);
    let session = hub.start("long");
    let first = Call::start(&hub, &session, "jira_write");
    let request = asked(&hub, &session, 1);
    let second = Call::start(&hub, &session, "jira_write");
    asked(&hub, &session, 2);
    let read = Call::start(&hub, &session, "jira_read");
    let other = asked(&hub, &session, 3);

    answer(&hub, &session, &request, "allow_session");
    assert_eq!(first.outcome(), done());
    assert_eq!(second.outcome(), done());
    let left = questions(&hub, &session);
    assert_eq!(left, [(other.clone(), "Jira: jira_read".to_string())]);
    assert_eq!(fake.calls().len(), 2);
    answer(&hub, &session, &other, "deny");
    assert_eq!(read.outcome(), Err(SAID_NO.to_string()));
}

#[test]
fn allowed_after_a_resume() {
    let (hub, fake) = hub(None);
    let session = hub.start("long");
    let call = Call::start(&hub, &session, "jira_write");
    let request = asked(&hub, &session, 1);
    answer(&hub, &session, &request, "allow_session");
    assert_eq!(call.outcome(), done());

    hub.end(&session);
    hub.script(json!({}), json!({}), &[&session]);
    let r = hub.post(&session, "resume", "{}");
    assert_eq!(r.status, 200, "{}", r.body);
    let again = Call::start(&hub, &session, "jira_write");
    assert_eq!(again.outcome(), done());
    assert_eq!(fake.calls().len(), 2);
}
