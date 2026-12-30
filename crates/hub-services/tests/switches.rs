#![cfg(feature = "testing")]

//! Turning a service off for one agent, or for the agents of one kind in one project.

mod common;

use common::*;
use hub_base::tool::{Approved, Called, Decision, Place, ToolOutcome};
use hub_services::Setting;
use serde_json::{Value, json};

const OFF: &str = "The user turned Jira off for this session in Alweice Hub.";
const NOT_CONNECTED: &str =
    "Jira is not connected. Ask the user to connect it in Alweice Hub, Settings, Services.";
const SIGN_IN_AGAIN: &str =
    "Alweice Hub has to be signed in to Jira again. Ask the user to do it in Settings, Services.";
const TOOL_OFF: &str = "The user turned this tool off in Alweice Hub.";
const PROJECT: &str = "d:\\work\\.git";

fn at(agent: &str, project: Option<&str>) -> Place {
    Place {
        agent: agent.to_string(),
        kind: "claude".to_string(),
        project: project.map(str::to_string),
    }
}

/// Signed in, with the tools `off`, `ask` and `allow`, set to what they are called.
fn signed_in() -> (TestCore, String, FakeService) {
    let (core, cookie, fake) = start_with_jira();
    fake.set_tools(["off", "ask", "allow"].map(tool).to_vec());
    fake.sign_in(&core, &cookie);
    let set = [("off", Setting::Off), ("ask", Setting::Ask)];
    let set = set.map(|(tool, setting)| (tool.to_string(), setting));
    let set = core.state().services.set_tools("jira", set.into());
    core.rt.block_on(set).unwrap();
    (core, cookie, fake)
}

fn put(core: &TestCore, cookie: &str, service: &str, body: &Value) -> Resp {
    let path = format!("{SERVICES}/{service}/switches");
    browser(core, cookie, "PUT", &path, Some(&body.to_string()))
}

/// Sets a switch of `jira`; all of its switches then.
fn set(core: &TestCore, cookie: &str, body: Value) -> Value {
    let r = put(core, cookie, "jira", &body);
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json(), services(core, cookie)["services"][0]);
    r.json()["switches"].take()
}

fn set_agent(core: &TestCore, cookie: &str, agent: &str, on: bool) -> Value {
    let body = json!({ "machine": "local", "agent": agent, "on": on });
    set(core, cookie, body)
}

fn set_project(core: &TestCore, cookie: &str, kind: &str, on: Value) -> Value {
    let body = json!({ "machine": "local", "project": PROJECT, "kind": kind, "on": on });
    set(core, cookie, body)
}

fn shown(core: &TestCore, cookie: &str) -> Value {
    services(core, cookie)["services"][0]["switches"].take()
}

/// A call in the session `s1` on this machine.
fn use_tool(core: &TestCore, place: &Place, tool: &str, by: Option<Approved>) -> Called {
    let services = &core.state().services;
    let call = services.call_as("local", "s1", place, tool, json!({}), by);
    core.rt.block_on(call)
}

fn decide(core: &TestCore, place: &Place, tool: &str) -> Decision {
    let services = &core.state().services;
    services.decide("local", "s1", place, tool)
}

fn told(text: &str) -> Called {
    Called::Done(ToolOutcome::Err(text.to_string()))
}

/// The names of what an agent that starts at `place` gets.
fn given(core: &TestCore, machine: &str, place: &Place) -> Vec<String> {
    let tools = core.state().services.tools(machine, place);
    tools.into_iter().map(|tool| tool.name).collect()
}

#[test]
fn the_first_reason_is_told() {
    let (core, cookie, fake) = signed_in();
    let place = at("a1", None);
    let expect = |tool: &str, why: &str| {
        assert_eq!(use_tool(&core, &place, tool, None), told(why), "{tool}");
        let refused = Decision::Refused(why.to_string());
        assert_eq!(decide(&core, &place, tool), refused, "{tool}");
    };
    expect("jira_nope", "Unknown tool: jira_nope");
    expect("jira_off", TOOL_OFF);

    set_agent(&core, &cookie, "a1", false);
    let all = ["jira_nope", "jira_off", "jira_ask", "jira_allow"];
    all.into_iter().for_each(|tool| expect(tool, OFF));
    expect("other_tool", "Unknown tool: other_tool");
    end_sign_in(&core, &fake);
    all.into_iter().for_each(|tool| expect(tool, SIGN_IN_AGAIN));
    assert_eq!(disconnect(&core, &cookie).status, 204);
    all.into_iter().for_each(|tool| expect(tool, NOT_CONNECTED));
    assert!(fake.calls().is_empty());
}

#[test]
fn off_whatever_was_allowed() {
    let (core, cookie, fake) = signed_in();
    let (agent, project) = (at("a1", None), at("a2", Some(PROJECT)));
    set_agent(&core, &cookie, "a1", false);
    set_project(&core, &cookie, "claude", json!(false));
    for place in [&agent, &project] {
        for approved in [None, Some(Approved::Once), Some(Approved::Session)] {
            for tool in ["jira_ask", "jira_allow"] {
                assert_eq!(use_tool(&core, place, tool, approved), told(OFF));
            }
        }
    }
    assert_eq!(count(&core, "service_allowed"), 0);
    assert!(fake.calls().is_empty());

    // On again, the tool's own setting counts.
    set_agent(&core, &cookie, "a1", true);
    assert_eq!(use_tool(&core, &agent, "jira_ask", None), Called::Ask);
    // What was allowed for the session stays while the service is off.
    use_tool(&core, &agent, "jira_ask", Some(Approved::Session));
    set_agent(&core, &cookie, "a1", false);
    assert_eq!(use_tool(&core, &agent, "jira_ask", None), told(OFF));
    set_agent(&core, &cookie, "a1", true);
    assert_eq!(decide(&core, &agent, "jira_ask"), Decision::Go);
    assert_eq!(fake.calls().len(), 1);
}

#[test]
fn the_tools_of_an_agent() {
    let (fake, other) = (FakeService::start(), FakeService::start());
    let wiki = Service {
        id: "wiki".to_string(),
        name: "Wiki".to_string(),
        ..other.service()
    };
    let (core, cookie) = start(with(&[fake.service(), wiki]));
    fake.set_tools(vec![tool("a")]);
    other.set_tools(vec![tool("b")]);
    fake.sign_in(&core, &cookie);
    let r = browser(
        &core,
        &cookie,
        "POST",
        "/api/services/wiki/connect",
        Some("{}"),
    );
    let url = r.json()["url"].as_str().unwrap().to_string();
    assert_eq!(come_back(&core, &cookie, &other, &url).status, 200);
    let (place, both) = (at("a1", Some(PROJECT)), ["jira_a", "wiki_b"]);
    wait_until("the tools of both", || {
        given(&core, "local", &place) == both
    });

    set_agent(&core, &cookie, "a1", false);
    assert_eq!(given(&core, "local", &place), ["wiki_b"]);
    assert_eq!(given(&core, "local", &at("a2", None)), both);
    assert_eq!(given(&core, "m1", &place), both);
    set_project(&core, &cookie, "claude", json!(true));
    assert_eq!(given(&core, "local", &place), both);
    assert_eq!(given(&core, "local", &at("a1", None)), ["wiki_b"]);

    // Neither do its calls and decisions, there.
    let services = &core.state().services;
    set_project(&core, &cookie, "claude", json!(false));
    let there = services.decide("m1", "s1", &place, "jira_a");
    assert_eq!(there, Decision::Go);
    let wiki = decide(&core, &place, "wiki_b");
    assert_eq!(wiki, Decision::Go);
}

#[test]
fn setting_the_switches() {
    // Nobody has to be signed in.
    let (core, cookie, fake) = start_with_jira();
    let local = |switches: Value| json!({ "local": switches });
    assert_eq!(shown(&core, &cookie), json!({}));

    let now = set_agent(&core, &cookie, "b", false);
    assert_eq!(now, local(json!({ "off": ["b"], "projects": {} })));
    let now = set_agent(&core, &cookie, "a", false);
    assert_eq!(now, local(json!({ "off": ["a", "b"], "projects": {} })));
    set_agent(&core, &cookie, "b", true);
    let now = set_agent(&core, &cookie, "a", true);
    assert_eq!(now, json!({}));

    let now = set_project(&core, &cookie, "codex", json!(true));
    let projects = |kinds: Value| local(json!({ "off": [], "projects": { PROJECT: kinds } }));
    assert_eq!(now, projects(json!({ "codex": true })));
    let now = set_project(&core, &cookie, "claude", json!(false));
    assert_eq!(now, projects(json!({ "claude": false, "codex": true })));
    let now = set_project(&core, &cookie, "codex", json!(false));
    assert_eq!(now, projects(json!({ "claude": false, "codex": false })));
    let now = set_project(&core, &cookie, "codex", json!(null));
    assert_eq!(now, projects(json!({ "claude": false })));

    let there = json!({ "machine": "m1", "agent": "a", "on": false });
    let now = set(&core, &cookie, there);
    assert_eq!(now["m1"], json!({ "off": ["a"], "projects": {} }));
    let now = set_project(&core, &cookie, "claude", json!(null));
    assert_eq!(now, json!({ "m1": { "off": ["a"], "projects": {} } }));
    assert_eq!(count(&core, "service_projects"), 0);
    assert_eq!(count(&core, "service_agents"), 1);
    assert!(fake.seen(Step::Probe).is_empty());
}

#[test]
fn what_is_refused() {
    let (core, cookie, _) = start_with_jira();
    let before = set_agent(&core, &cookie, "a1", false);
    let either = "Give either \"agent\", or \"project\" and \"kind\".";
    let bool_only = "\"on\" must be true or false.";
    let bool_or_null = "\"on\" must be true, false or null.";
    let length = |key: &str| format!("\"{key}\" must have 1 to 4096 characters.");
    let string = |key: &str| format!("\"{key}\" must be a string.");
    let longest = "字".repeat(4096);
    let too_long = format!("{longest}x");
    let agent = json!({ "machine": "local", "agent": "a2", "on": false });
    let project = json!({ "machine": "local", "project": "p", "kind": "codex", "on": false });
    // `field` set to `value`, or left out.
    let but = |body: &Value, field: &str, value: Option<Value>| {
        let mut body = body.clone();
        match value {
            Some(value) => body[field] = value,
            None => drop(body.as_object_mut().unwrap().remove(field)),
        }
        body
    };
    let mut cases = vec![
        (json!([]), "The body must be a JSON object.".to_string()),
        (but(&agent, "project", Some(json!("p"))), either.to_string()),
        (
            but(&agent, "kind", Some(json!("codex"))),
            either.to_string(),
        ),
        (but(&agent, "agent", None), either.to_string()),
        (
            but(&project, "agent", Some(json!("a2"))),
            either.to_string(),
        ),
        (but(&project, "project", None), string("project")),
        (but(&project, "kind", None), string("kind")),
    ];
    for on in [None, Some(json!(null)), Some(json!("no")), Some(json!(0))] {
        cases.push((but(&agent, "on", on), bool_only.to_string()));
    }
    for on in [None, Some(json!("no")), Some(json!(0))] {
        cases.push((but(&project, "on", on), bool_or_null.to_string()));
    }
    for (body, keys) in [
        (&agent, &["machine", "agent"][..]),
        (&project, &["machine", "project", "kind"]),
    ] {
        for key in keys {
            cases.push((but(body, key, Some(json!(1))), string(key)));
            for id in ["", &too_long] {
                cases.push((but(body, key, Some(json!(id))), length(key)));
            }
        }
    }
    cases.push((but(&agent, "machine", None), string("machine")));
    for (body, message) in cases {
        let r = put(&core, &cookie, "jira", &body);
        assert_error(&r, 400, "BAD_REQUEST", &message);
    }
    let r = put(&core, &cookie, "nope", &agent);
    assert_error(&r, 404, "NOT_FOUND", "Not found.");

    let body = agent.to_string();
    let path = "/api/services/jira/switches";
    let headers = [("Origin", &*origin(&core)), JSON];
    let r = core.req("PUT", path, &headers, Some(&body));
    assert_error(&r, 401, "UNAUTHORIZED", "Sign in first.");
    let r = with_token(&core, "PUT", path, Some(&body));
    let message = "This is only for a signed-in browser.";
    assert_error(&r, 403, "BROWSER_ONLY", message);
    let r = browser(&core, &cookie, "POST", "/api/lock", Some("{}"));
    assert_eq!(r.status, 204, "{}", r.body);
    let r = put(&core, &cookie, "jira", &agent);
    assert_error(&r, 423, "LOCKED", "The Hub is locked.");
    unlock(&core, &cookie);
    assert_eq!(shown(&core, &cookie), before);

    // As long as it may be, in characters and not in bytes.
    let now = set_agent(&core, &cookie, &longest, false);
    assert_eq!(now["local"]["off"], json!(["a1", longest]));
}

#[test]
fn the_switches_stay() {
    let (mut core, cookie, fake) = signed_in();
    set_agent(&core, &cookie, "a1", false);
    set_project(&core, &cookie, "claude", json!(true));
    let there = json!({ "machine": "m1", "project": PROJECT, "kind": "codex", "on": false });
    let before = set(&core, &cookie, there);
    let expected = json!({
        "local": { "off": ["a1"], "projects": { PROJECT: { "claude": true } } },
        "m1": { "off": [], "projects": { PROJECT: { "codex": false } } },
    });
    assert_eq!(before, expected);

    core.restart_on_same_port();
    unlock(&core, &cookie);
    assert_eq!(shown(&core, &cookie), before);
    assert_eq!(disconnect(&core, &cookie).status, 204);
    assert_eq!(shown(&core, &cookie), before);
    fake.sign_in(&core, &cookie);
    assert_eq!(shown(&core, &cookie), before);
    let place = at("a1", None);
    assert_eq!(use_tool(&core, &place, "jira_allow", None), told(OFF));
    let place = at("a1", Some(PROJECT));
    assert_eq!(decide(&core, &place, "jira_allow"), Decision::Go);
}

#[test]
fn a_change_is_told() {
    let (core, cookie, _) = start_with_jira();
    let changed = core.state().services.changed();
    let mut expected = (*changed.borrow(), events(&core, &cookie));
    let mut check = |changes: u64, what: &str| {
        expected = (expected.0 + changes, expected.1 + changes);
        let now = (*changed.borrow(), events(&core, &cookie));
        assert_eq!(now, expected, "{what}");
    };
    // It is on already.
    set_agent(&core, &cookie, "a1", true);
    check(0, "an agent that was on");
    for (on, changes) in [(false, 1), (false, 0), (true, 1), (true, 0)] {
        set_agent(&core, &cookie, "a1", on);
        check(changes, "an agent");
    }
    for (on, changes) in [
        (json!(null), 0),
        (json!(true), 1),
        (json!(true), 0),
        (json!(false), 1),
        (json!(null), 1),
        (json!(null), 0),
    ] {
        set_project(&core, &cookie, "claude", on);
        check(changes, "a project");
    }
}
