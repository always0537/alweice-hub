#![cfg(feature = "testing")]

//! What the user lets the agents do with each tool.

mod common;

use common::*;
use hub_base::tool::{Approved, Called, Decision, ToolDef, ToolOutcome};
use hub_services::{NotSet, Setting};
use serde_json::{Value, json};

const TURNED_OFF: &str = "The user turned this tool off in Alweice Hub.";
const NOT_CONNECTED: &str =
    "Jira is not connected. Ask the user to connect it in Alweice Hub, Settings, Services.";
const SIGN_IN_AGAIN: &str =
    "Alweice Hub has to be signed in to Jira again. Ask the user to do it in Settings, Services.";

/// Signed in, with these tools.
fn with_tools(tools: &[Value]) -> (TestCore, String, FakeService) {
    let (core, cookie, fake) = start_with_jira();
    fake.set_tools(tools.to_vec());
    fake.sign_in(&core, &cookie);
    wait_until_listed(&core);
    (core, cookie, fake)
}

/// Signed in, with the tools `off`, `ask`, `ask2` and `allow`, set to what they are called.
fn with_each_setting() -> (TestCore, String, FakeService) {
    let (core, cookie, fake) = with_tools(&["off", "ask", "ask2", "allow"].map(tool));
    let ask = Setting::Ask;
    set(&core, &[("off", Setting::Off), ("ask", ask), ("ask2", ask)]);
    (core, cookie, fake)
}

fn set(core: &TestCore, tools: &[(&str, Setting)]) {
    let set = tools.iter().map(|(tool, to)| (tool.to_string(), *to));
    let set = core.state().services.set_tools("jira", set.collect());
    core.rt.block_on(set).unwrap();
}

/// What an agent that starts now gets.
fn given(core: &TestCore) -> Vec<ToolDef> {
    core.state().services.tools()
}

fn given_names(core: &TestCore) -> Vec<String> {
    given(core).into_iter().map(|tool| tool.name).collect()
}

fn call_in(
    core: &TestCore,
    machine: &str,
    session: &str,
    tool: &str,
    by: Option<Approved>,
) -> Called {
    let services = &core.state().services;
    let args = json!({ "a": [1] });
    core.rt
        .block_on(services.call_as(machine, session, tool, args, by))
}

/// A call of session `s1` on this machine.
fn use_tool(core: &TestCore, tool: &str, approved: Option<Approved>) -> Called {
    call_in(core, "local", "s1", tool, approved)
}

fn decide(core: &TestCore, tool: &str) -> Decision {
    core.state().services.decide("local", "s1", tool)
}

fn done() -> Called {
    Called::Done(ToolOutcome::Mcp {
        content: vec![json!({ "type": "text", "text": "done" })],
        is_error: false,
    })
}

fn told(text: &str) -> Called {
    Called::Done(ToolOutcome::Err(text.to_string()))
}

/// The service ends the sign-in, which the Hub learns as it reads the list.
fn end_sign_in(core: &TestCore, fake: &FakeService) {
    fake.expire();
    let reply = Reply::OAuthError("invalid_grant".to_string(), "No".to_string());
    fake.answer_next(Step::Renew, reply);
    core.state().services.refresh();
    wait_until("the end of the sign-in", || {
        status(core).state == ServiceState::SignInAgain
    });
}

#[test]
fn what_a_launch_gets() {
    let (fake, other) = (FakeService::start(), FakeService::start());
    let off = Service {
        id: "off".to_string(),
        ..other.service()
    };
    let (core, cookie) = start(with(&[fake.service(), off]));
    assert_eq!(given(&core), []);

    let full = json!({
        "name": "full",
        "title": "Full",
        "description": "Everything.",
        "inputSchema": { "type": "object", "x-more": [1] },
        "annotations": { "title": "Not this", "readOnlyHint": true },
        "outputSchema": {},
    });
    let bare = json!({ "name": "bare", "annotations": { "title": "Bare" } });
    fake.set_tools(vec![full, bare, tool("ask"), tool("off")]);
    fake.sign_in(&core, &cookie);
    wait_until_listed(&core);
    set(&core, &[("ask", Setting::Ask), ("off", Setting::Off)]);
    let tools = given(&core);
    let expected = [
        ToolDef {
            service: "Jira".to_string(),
            name: "jira_full".to_string(),
            title: Some("Full".to_string()),
            description: "Everything.".to_string(),
            input_schema: json!({ "type": "object", "x-more": [1] }),
            annotations: Some(json!({ "title": "Not this", "readOnlyHint": true })),
        },
        ToolDef {
            service: "Jira".to_string(),
            name: "jira_bare".to_string(),
            title: Some("Bare".to_string()),
            description: String::new(),
            input_schema: json!({ "type": "object" }),
            annotations: Some(json!({ "title": "Bare" })),
        },
    ];
    assert_eq!(tools[..2], expected);
    assert_eq!((tools.len(), tools[2].name.as_str()), (3, "jira_ask"));

    // Each start has the list read again for the next one.
    fake.set_tools(vec![tool("new")]);
    given(&core);
    wait_until("the new list", || given_names(&core) == ["jira_new"]);

    end_sign_in(&core, &fake);
    assert_eq!(given_names(&core), ["jira_new"]);
    assert_eq!(disconnect(&core, &cookie).status, 204);
    assert_eq!(given(&core), []);
    assert!(other.seen(Step::Probe).is_empty());
}

#[test]
fn the_names_agents_see() {
    // With `mcp__alweice-hub__jira_` before them: 64 characters and 65.
    let (fits, too_long) = ("a".repeat(41), "b".repeat(42));
    let names = [
        "plain",
        "jira_done",
        &fits,
        &too_long,
        "a.b",
        "same",
        "jira_same",
        "jira-x",
    ];
    let (core, _, fake) = with_tools(&names.map(tool));
    let fits = format!("jira_{fits}");
    let expected = ["jira_plain", "jira_done", &fits, "jira_jira-x"];
    assert_eq!(given_names(&core), expected);

    let noted = |name: &str| {
        let line = format!("service jira: the agents do not get the tool \"{name}\"");
        core_log(&core).matches(&line).count()
    };
    let left_out = [too_long.as_str(), "a.b", "same", "jira_same"];
    assert_eq!(left_out.map(noted), [1; 4]);
    assert_eq!(noted("plain"), 0);
    for name in left_out {
        let name = format!("jira_{}", name.trim_start_matches("jira_"));
        assert_eq!(
            use_tool(&core, &name, None),
            told(&format!("Unknown tool: {name}"))
        );
    }
    assert!(fake.calls().is_empty());

    assert_eq!(use_tool(&core, "jira_done", None), done());
    assert_eq!(use_tool(&core, "jira_plain", None), done());
    let called: Vec<_> = fake.calls().into_iter().map(|call| call.tool).collect();
    assert_eq!(called, ["jira_done", "plain"]);

    // The same list is not logged again.
    fake.set_tools(
        [names.as_slice(), &["last"]]
            .concat()
            .into_iter()
            .map(tool)
            .collect(),
    );
    core.state().services.refresh();
    wait_until("the new list", || given_names(&core).len() == 5);
    assert_eq!(left_out.map(noted), [1; 4]);
}

#[test]
fn each_call_is_decided() {
    let (core, _, fake) = with_each_setting();
    assert_eq!(use_tool(&core, "jira_off", None), told(TURNED_OFF));
    assert_eq!(use_tool(&core, "jira_ask", None), Called::Ask);
    assert!(fake.calls().is_empty());
    assert_eq!(use_tool(&core, "jira_allow", None), done());
    let calls = fake.calls();
    assert_eq!((calls.len(), calls[0].tool.as_str()), (1, "allow"));
    assert_eq!(calls[0].args, json!({ "a": [1] }));
}

#[test]
fn once_is_once() {
    let (core, _, fake) = with_each_setting();
    assert_eq!(use_tool(&core, "jira_ask", Some(Approved::Once)), done());
    assert_eq!(use_tool(&core, "jira_ask", None), Called::Ask);
    assert_eq!(fake.calls().len(), 1);
}

#[test]
fn allowed_for_the_session() {
    let (mut core, _, fake) = with_each_setting();
    let session = Some(Approved::Session);
    assert_eq!(use_tool(&core, "jira_ask", session), done());
    let others = |core: &TestCore| {
        assert_eq!(call_in(core, "local", "s2", "jira_ask", None), Called::Ask);
        assert_eq!(call_in(core, "m1", "s1", "jira_ask", None), Called::Ask);
        assert_eq!(use_tool(core, "jira_ask2", None), Called::Ask);
    };
    assert_eq!(use_tool(&core, "jira_ask", None), done());
    others(&core);
    core.restart();
    assert_eq!(use_tool(&core, "jira_ask", None), done());
    others(&core);
    assert_eq!(fake.calls().len(), 3);

    // What cannot be kept is not done.
    core.db().execute("DROP TABLE service_allowed", []).unwrap();
    let text =
        "Nothing was done: Alweice Hub could not save that the user allowed this. Try again.";
    assert_eq!(use_tool(&core, "jira_ask2", session), told(text));
    assert_eq!(use_tool(&core, "jira_ask2", None), Called::Ask);
    assert_eq!(fake.calls().len(), 3);
}

#[test]
fn approval_does_not_beat_off() {
    let (core, _, fake) = with_each_setting();
    assert_eq!(use_tool(&core, "jira_ask", None), Called::Ask);
    set(&core, &[("ask", Setting::Off)]);
    for approved in [Approved::Once, Approved::Session] {
        let answer = use_tool(&core, "jira_ask", Some(approved));
        assert_eq!(answer, told(TURNED_OFF));
    }
    assert!(fake.calls().is_empty());
    // Nor was it kept for later.
    set(&core, &[("ask", Setting::Ask)]);
    assert_eq!(use_tool(&core, "jira_ask", None), Called::Ask);
}

#[test]
fn what_the_agent_is_told() {
    let (core, cookie, fake) = with_each_setting();
    for (reply, text) in [
        (
            Reply::Redirect(307),
            "Could not reach Jira: It sent the Hub to another address.",
        ),
        (
            Reply::RpcError("Not today".to_string()),
            "Jira refused: Not today.",
        ),
        (
            Reply::Drop,
            "It is not known whether this was done. Check before trying again.",
        ),
    ] {
        fake.answer_next(Step::Call, reply);
        assert_eq!(use_tool(&core, "jira_allow", None), told(text));
    }
    for name in ["jira_nope", "jira", "nope_allow", "allow"] {
        assert_eq!(
            use_tool(&core, name, None),
            told(&format!("Unknown tool: {name}"))
        );
    }

    fake.expire();
    let reply = Reply::OAuthError("invalid_grant".to_string(), "No".to_string());
    fake.answer_next(Step::Renew, reply);
    assert_eq!(use_tool(&core, "jira_allow", None), told(SIGN_IN_AGAIN));
    let calls = fake.calls().len();
    for name in ["jira_allow", "jira_ask", "jira_off", "jira_nope"] {
        assert_eq!(use_tool(&core, name, None), told(SIGN_IN_AGAIN), "{name}");
    }
    assert_eq!(disconnect(&core, &cookie).status, 204);
    for name in ["jira_allow", "jira_ask", "jira_nope"] {
        assert_eq!(use_tool(&core, name, None), told(NOT_CONNECTED), "{name}");
    }
    assert_eq!(fake.calls().len(), calls);

    fake.set_tools(vec![tool("new")]);
    fake.sign_in(&core, &cookie);
    wait_until_listed(&core);
    let gone = told("Unknown tool: jira_allow");
    assert_eq!(use_tool(&core, "jira_allow", None), gone);
    assert_eq!(fake.calls().len(), calls);
}

#[test]
fn deciding_does_nothing() {
    let (core, cookie, fake) = with_each_setting();
    let refused = |text: &str| Decision::Refused(text.to_string());
    use_tool(&core, "jira_ask2", Some(Approved::Session));
    let calls = fake.calls().len();
    assert_eq!(decide(&core, "jira_allow"), Decision::Go);
    assert_eq!(decide(&core, "jira_off"), refused(TURNED_OFF));
    assert_eq!(decide(&core, "jira_ask"), Decision::Ask);
    assert_eq!(decide(&core, "jira_ask2"), Decision::Go);
    assert_eq!(
        decide(&core, "jira_nope"),
        refused("Unknown tool: jira_nope")
    );
    end_sign_in(&core, &fake);
    for name in ["jira_allow", "jira_ask", "jira_off"] {
        assert_eq!(decide(&core, name), refused(SIGN_IN_AGAIN), "{name}");
    }
    assert_eq!(disconnect(&core, &cookie).status, 204);
    assert_eq!(decide(&core, "jira_ask"), refused(NOT_CONNECTED));
    assert_eq!(fake.calls().len(), calls);

    // It cannot see that nobody answers there.
    let (core, _, fake) = with_each_setting();
    fake.close();
    assert_eq!(decide(&core, "jira_allow"), Decision::Go);
    assert!(fake.calls().is_empty());
}

#[test]
fn changes_are_counted() {
    let (core, cookie, fake) = start_with_jira();
    let changed = core.state().services.changed();
    let count = || *changed.borrow();
    assert_eq!(disconnect(&core, &cookie).status, 204);
    assert_eq!(count(), 0);
    fake.sign_in(&core, &cookie);
    wait_until_listed(&core);
    assert_eq!(count(), 1);
    // Signed in again without signing out.
    fake.sign_in(&core, &cookie);
    wait_until_listed(&core);
    assert_eq!(count(), 2);

    let (one, both) = (
        [("getJiraIssue", Setting::Ask)],
        [
            ("getJiraIssue", Setting::Ask),
            ("createJiraIssue", Setting::Allow),
        ],
    );
    set(&core, &one);
    assert_eq!(count(), 3);
    set(&core, &one);
    set(&core, &both);
    set(&core, &[]);
    assert_eq!(count(), 3);

    let name = "jira_getJiraIssue";
    use_tool(&core, name, Some(Approved::Once));
    assert_eq!(count(), 3);
    use_tool(&core, name, Some(Approved::Session));
    assert_eq!(count(), 4);
    use_tool(&core, name, Some(Approved::Session));
    // Another access token is the same sign-in.
    fake.expire();
    assert_eq!(use_tool(&core, name, None), done());
    assert_eq!(count(), 4);

    end_sign_in(&core, &fake);
    assert_eq!(count(), 5);
    assert_eq!(disconnect(&core, &cookie).status, 204);
    assert_eq!(count(), 6);
}

#[test]
fn only_what_is_there_can_be_set() {
    let (core, _, _) = with_tools(&[tool("a")]);
    let set = |service: &str, tool: &str| {
        let set = [(tool.to_string(), Setting::Off)].into();
        let services = &core.state().services;
        core.rt.block_on(services.set_tools(service, set))
    };
    assert_eq!(set("nope", "a"), Err(NotSet::NoService));
    assert_eq!(set("jira", "b"), Err(NotSet::NoTool("b".to_string())));
    assert_eq!(set("jira", "a"), Ok(()));
}
