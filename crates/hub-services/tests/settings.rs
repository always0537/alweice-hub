#![cfg(feature = "testing")]

mod common;

use common::*;
use hub_live::tool::{Approved, Called, Place, ToolDef, ToolOutcome};
use hub_services::Setting;
use serde_json::{Value, json};

const TURNED_OFF: &str = "The user turned this tool off in Alweice Hub.";

fn with_tools(tools: &[Value]) -> (TestCore, String, FakeService) {
    let (core, cookie, fake) = start_with_jira();
    fake.set_tools(tools.to_vec());
    fake.sign_in(&core, &cookie);
    (core, cookie, fake)
}

fn with_each_setting() -> (TestCore, String, FakeService) {
    let (core, cookie, fake) = with_tools(&["off", "ask", "ask2", "allow"].map(tool));
    let ask = Setting::Ask;
    set(&core, &[("off", Setting::Off), ("ask", ask), ("ask2", ask)]);
    (core, cookie, fake)
}

fn set(core: &TestCore, tools: &[(&str, Setting)]) {
    let set = tools.iter().map(|(tool, to)| (tool.to_string(), *to));
    let account = account(core);
    let set = core.state().services.set_tools(&account, set.collect());
    core.rt.block_on(set).unwrap();
}

fn place() -> Place {
    Place {
        agent: "a1".to_string(),
        kind: "claude".to_string(),
        project: None,
    }
}

fn given(core: &TestCore) -> Vec<ToolDef> {
    core.state().services.tools("local", &place())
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
        .block_on(services.call_as(machine, session, &place(), tool, args, by))
}

fn use_tool(core: &TestCore, tool: &str, approved: Option<Approved>) -> Called {
    call_in(core, "local", "s1", tool, approved)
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

fn shown(service: &Value) -> Value {
    let tools = service["tools"].as_array().unwrap().iter();
    let pairs = tools.map(|tool| (tool["name"].as_str().unwrap(), tool["setting"].clone()));
    pairs.collect()
}

#[test]
fn only_a_browser_signed_in_here() {
    let (core, cookie, fake) = with_tools(&[tool("a")]);
    let before = requests(&fake);
    let set = json!({ "set": { "a": "off" } }).to_string();
    let client_id = r#"{"clientId":"12.34"}"#;
    let [tools, app] = ["tools", "app"].map(|rest| path(&core, &cookie, rest));
    let account = format!("/api/services/accounts/{}", account(&core));
    let described = r#"{"name":"other","about":""}"#;
    let new = json!({ "service": "jira", "name": "new", "about": "" }).to_string();
    let requests_of = [
        ("GET", "/api/services", None),
        ("POST", "/api/services/refresh", Some("{}")),
        ("PUT", tools.as_str(), Some(set.as_str())),
        ("PUT", app.as_str(), Some(client_id)),
        ("POST", "/api/services/accounts", Some(new.as_str())),
        ("PUT", account.as_str(), Some(described)),
        ("DELETE", account.as_str(), None),
    ];
    for (method, path, body) in requests_of {
        let r = core.req(method, path, &[("Origin", &origin(&core)), JSON], body);
        assert_error(&r, 401, "UNAUTHORIZED", "Sign in first.");
        let r = with_token(&core, method, path, body);
        let message = "This is only for a signed-in browser.";
        assert_error(&r, 403, "BROWSER_ONLY", message);
    }
    let r = browser(&core, &cookie, "POST", "/api/lock", Some("{}"));
    assert_eq!(r.status, 204, "{}", r.body);
    for (method, path, body) in requests_of {
        let r = browser(&core, &cookie, method, path, body);
        assert_eq!((r.status, r.code().as_str()), (423, "LOCKED"), "{path}");
    }
    unlock(&core, &cookie);
    let now = services(&core, &cookie);
    assert_eq!(
        shown(&now["services"][0]["accounts"][0]),
        json!({ "a": "allow" })
    );
    assert_eq!(requests(&fake), before);
}
