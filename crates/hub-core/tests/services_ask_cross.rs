#![cfg(feature = "test-hooks")]

//! The user is asked before an agent uses a tool of an outside service (PRD-72).

mod common;

use std::net::Shutdown;
use std::time::Duration;

use common::live::wait_until;
use common::messages::Hub;
use common::services::{Call, asked, hub_with_jira, questions, set};
use hub_services::testing::FakeService;
use serde_json::{Value, json};

const SAID_NO: &str = "The user said no.";

/// A core signed in to a fake Jira with the tools `read` and `write`, which are asked about.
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
fn off_and_disconnect_while_waiting() {
    let (hub, fake) = hub(None);
    let session = hub.start("long");
    let write = Call::start(&hub, &session, "jira_write");
    asked(&hub, &session, 1);
    let read = Call::start(&hub, &session, "jira_read");
    asked(&hub, &session, 2);

    set(&hub, "write", "off");
    let off = "The user turned this tool off in Alweice Hub.";
    assert_eq!(write.outcome(), Err(off.to_string()));
    assert_eq!(questions(&hub, &session).len(), 1);
    let r = hub.page("DELETE", "/api/services/jira/sign-in", "{}");
    assert_eq!(r.status, 204, "{}", r.body);
    let away =
        "Jira is not connected. Ask the user to connect it in Alweice Hub, Settings, Services.";
    assert_eq!(read.outcome(), Err(away.to_string()));
    assert!(questions(&hub, &session).is_empty());
    assert!(fake.calls().is_empty());
}

#[test]
fn the_agent_gave_up() {
    let (hub, fake) = hub(None);
    let session = hub.start("long");
    let call = Call::start(&hub, &session, "jira_write");
    let request = asked(&hub, &session, 1);
    call.socket.shutdown(Shutdown::Both).unwrap();
    wait_until("the question to go", || {
        questions(&hub, &session).is_empty()
    });
    let body = json!({ "optionId": "allow" }).to_string();
    let r = hub.post(&session, &format!("requests/{request}"), &body);
    assert_eq!((r.status, r.code().as_str()), (409, "ALREADY_ANSWERED"));
    assert!(fake.calls().is_empty());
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

/// An agent that waits half a second for the user, and is told to go on.
#[test]
fn answered_after_the_call() {
    let (hub, fake) = hub(Some(Duration::from_millis(75_500)));
    let session = hub.start("long");
    let first = Call::start(&hub, &session, "jira_write");
    let told = first.outcome().unwrap();
    assert!(told.starts_with("The user has not answered yet"), "{told}");
    let request = asked(&hub, &session, 1);
    answer(&hub, &session, &request, "allow");
    wait_until("the message", || {
        let given = hub.given(&session);
        let message = "[Alweice Hub] The user answered: allowed.";
        given.iter().any(|(_, text)| text.starts_with(message))
    });
    assert!(fake.calls().is_empty());
    let again = Call::start(&hub, &session, "jira_write");
    assert_eq!(again.outcome(), done());
    assert_eq!(fake.calls().len(), 1);
}
