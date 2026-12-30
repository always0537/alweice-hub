#![cfg(feature = "testing")]

//! What the user lets the agents do with each tool.

mod common;

use common::*;
use hub_base::tool::{Approved, Called, Decision, Place, ToolDef, ToolOutcome};
use hub_services::{NotSet, Setting};
use serde_json::{Value, json};

const TURNED_OFF: &str = "The user turned this tool off in Alweice Hub.";
const NOT_CONNECTED: &str =
    "Jira is not connected. Ask the user to connect it in Alweice Hub, Settings, Services.";
const SIGN_IN_AGAIN: &str =
    "Alweice Hub has to be signed in to Jira again. Ask the user to do it in Settings, Services.";

fn with_tools(tools: &[Value]) -> (TestCore, String, FakeService) {
    let (core, cookie, fake) = start_with_jira();
    fake.set_tools(tools.to_vec());
    fake.sign_in(&core, &cookie);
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

/// Nothing is off there.
fn place() -> Place {
    Place {
        agent: "a1".to_string(),
        kind: "claude".to_string(),
        project: None,
    }
}

/// What an agent that starts now gets.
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

/// A call of session `s1` on this machine.
fn use_tool(core: &TestCore, tool: &str, approved: Option<Approved>) -> Called {
    call_in(core, "local", "s1", tool, approved)
}

fn decide(core: &TestCore, tool: &str) -> Decision {
    core.state().services.decide("local", "s1", &place(), tool)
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
fn a_short_prefix() {
    let fake = FakeService::start();
    let x = Service {
        id: "x".to_string(),
        name: "X".to_string(),
        tool_prefix: Some("y".to_string()),
        ..fake.service()
    };
    let (core, cookie) = start(with(&[x]));
    fake.set_tools(["a", "y_b", "x_c", "a.b"].map(tool).to_vec());
    fake.sign_in_to("x", &core, &cookie);
    assert_eq!(given_names(&core), ["y_a", "y_b", "y_x_c"]);
    let logged = "service x: the agents do not get the tool \"a.b\"";
    assert!(core_log(&core).contains(logged));

    for name in ["y_a", "y_b", "y_x_c"] {
        assert_eq!(use_tool(&core, name, None), done());
    }
    let called: Vec<_> = fake.calls().into_iter().map(|call| call.tool).collect();
    assert_eq!(called, ["a", "y_b", "x_c"]);
    for name in ["x_a", "x_c"] {
        let unknown = told(&format!("Unknown tool: {name}"));
        assert_eq!(use_tool(&core, name, None), unknown);
    }

    let r = put(&core, &cookie, "x", &json!({ "set": { "y_a": "off" } }));
    assert_error(&r, 400, "BAD_REQUEST", "X has no tool \"y_a\".");
    let r = put(&core, &cookie, "x", &json!({ "set": { "a": "off" } }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(rows(&core), [("a".to_string(), "off".to_string())]);
    assert_eq!(use_tool(&core, "y_a", None), told(TURNED_OFF));
    assert_eq!(given_names(&core), ["y_b", "y_x_c"]);
    assert_eq!(fake.calls().len(), 3);
}

#[test]
fn two_services_do_not_touch_each_other() {
    let (jira, wiki) = (FakeService::start(), FakeService::start());
    let wiki_service = Service {
        id: "wiki".to_string(),
        name: "Wiki".to_string(),
        ..wiki.service()
    };
    let (core, cookie) = start(with(&[jira.service(), wiki_service]));
    for fake in [&jira, &wiki] {
        fake.set_tools(["off", "ask", "allow"].map(tool).to_vec());
    }
    let shown = |n: usize| services(&core, &cookie)["services"][n].clone();
    let jira_off = shown(0);
    wiki.sign_in_to("wiki", &core, &cookie);
    assert_eq!(shown(0), jira_off);
    let r = put(
        &core,
        &cookie,
        "wiki",
        &json!({ "set": { "off": "off", "ask": "ask" } }),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    use_tool(&core, "wiki_ask", Some(Approved::Session));

    let wiki_before = shown(1);
    let wiki_is_as_before = |after: &str| {
        assert_eq!(shown(1), wiki_before, "{after}");
        let names = given_names(&core).into_iter();
        let names: Vec<_> = names.filter(|name| name.starts_with("wiki_")).collect();
        assert_eq!(names, ["wiki_ask", "wiki_allow"], "{after}");
        assert_eq!(use_tool(&core, "wiki_off", None), told(TURNED_OFF));
        for name in ["wiki_ask", "wiki_allow"] {
            let calls = wiki.calls().len();
            assert_eq!(use_tool(&core, name, None), done(), "{after}: {name}");
            assert_eq!(wiki.calls().len(), calls + 1, "{after}: {name}");
        }
    };

    jira.sign_in(&core, &cookie);
    wiki_is_as_before("signing in");
    change(&core, &cookie, json!({ "allow": "off", "ask": "ask" }));
    wiki_is_as_before("changing tools");
    let off = json!({ "machine": "local", "agent": "a1", "on": false }).to_string();
    let path = format!("{SERVICES}/jira/switches");
    let r = browser(&core, &cookie, "PUT", &path, Some(&off));
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(given_names(&core).iter().all(|n| n.starts_with("wiki_")));
    wiki_is_as_before("turning it off for an agent");
    end_sign_in(&core, &jira);
    wiki_is_as_before("the end of the sign-in");
    assert_eq!(disconnect(&core, &cookie).status, 204);
    wiki_is_as_before("signing out");
    assert!(jira.calls().is_empty());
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
    assert_eq!(count(), 1);
    // Signed in again without signing out.
    fake.sign_in(&core, &cookie);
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

fn put(core: &TestCore, cookie: &str, service: &str, body: &Value) -> Resp {
    let path = format!("{SERVICES}/{service}/tools");
    browser(core, cookie, "PUT", &path, Some(&body.to_string()))
}

/// Changes settings as the page does; the service it answers with.
fn change(core: &TestCore, cookie: &str, set: Value) -> Value {
    let r = put(core, cookie, "jira", &json!({ "set": set }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json(), services(core, cookie)["services"][0]);
    r.json()
}

fn shown(service: &Value) -> Value {
    let tools = service["tools"].as_array().unwrap().iter();
    let pairs = tools.map(|tool| (tool["name"].as_str().unwrap(), tool["setting"].clone()));
    pairs.collect()
}

fn rows(core: &TestCore) -> Vec<(String, String)> {
    let db = core.db();
    let sql = "SELECT tool, setting FROM service_tools ORDER BY tool";
    let mut sql = db.prepare(sql).unwrap();
    let rows = sql.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    rows.map(Result::unwrap).collect()
}

fn requests(fake: &FakeService) -> usize {
    let steps = [
        Step::Probe,
        Step::Metadata,
        Step::Register,
        Step::Exchange,
        Step::Renew,
        Step::Revoke,
        Step::Initialize,
        Step::Initialized,
        Step::List,
        Step::Account,
        Step::Call,
    ];
    steps.iter().map(|step| fake.seen(*step).len()).sum()
}

#[test]
fn the_whole_answer() {
    let mut expected = json!({
        "id": "jira",
        "name": "Jira",
        "about": "Read and change Jira issues",
        "signInHint": null,
        "app": null,
        "state": "off",
        "problem": null,
        "account": null,
        "sites": [],
        "listedAt": null,
        "listProblem": null,
        "tools": [],
        "switches": {},
    });
    let all = |service: &Value| json!({ "services": [service] });
    // What the Hub offers.
    let (core, cookie) = start(Hooks::default());
    let bitbucket = json!({
        "id": "bitbucket",
        "name": "Bitbucket",
        "about": "Read, review and merge pull requests",
        "signInHint": "On the sign-in page, choose only your Bitbucket workspace. Atlassian refuses the sign-in when a Jira site is chosen too.",
        "app": null,
        "state": "off",
        "problem": null,
        "account": null,
        "sites": [],
        "listedAt": null,
        "listProblem": null,
        "tools": [],
        "switches": {},
    });
    let slack = json!({
        "id": "slack",
        "name": "Slack",
        "about": "Search, read and send messages",
        "signInHint": null,
        "app": {
            "hint": "In your Slack app's settings: Basic Information, App Credentials. The app needs PKCE and MCP turned on.",
            "clientId": null,
        },
        "state": "off",
        "problem": null,
        "account": null,
        "sites": [],
        "listedAt": null,
        "listProblem": null,
        "tools": [],
        "switches": {},
    });
    let offered = json!({ "services": [&expected, bitbucket, slack] });
    assert_eq!(services(&core, &cookie), offered);

    let (core, cookie, fake) = start_with_jira();
    assert_eq!(services(&core, &cookie), all(&expected));
    assert_eq!(requests(&fake), 0);

    fake.set_tools(vec![
        json!({
            "name": "read",
            "title": "Read it",
            "description": "Reads.",
            "inputSchema": { "type": "object" },
            "annotations": { "readOnlyHint": true },
        }),
        json!({
            "name": "write",
            "inputSchema": { "type": "object" },
            "annotations": { "title": "Write it", "readOnlyHint": "yes" },
        }),
        tool("a b"),
        tool("jira_write"),
    ]);
    fake.sign_in(&core, &cookie);
    let before = requests(&fake);
    let row = |name: &str, title: Option<&str>, description: &str, unusable: Option<&str>| {
        json!({
            "name": name,
            "title": title,
            "description": description,
            "readOnly": name == "read",
            "setting": "allow",
            "unusable": unusable,
        })
    };
    expected["state"] = json!("connected");
    expected["account"] = json!("Mei Lin");
    expected["sites"] = json!(["example.atlassian.net"]);
    expected["listedAt"] = json!(START);
    expected["tools"] = json!([
        row("read", Some("Read it"), "Reads.", None),
        row("write", Some("Write it"), "", Some("sameName")),
        row("a b", None, "What a b does.", Some("badName")),
        row(
            "jira_write",
            None,
            "What jira_write does.",
            Some("sameName")
        ),
    ]);
    assert_eq!(services(&core, &cookie), all(&expected));
    assert_eq!(requests(&fake), before);

    end_sign_in(&core, &fake);
    let before = requests(&fake);
    expected["state"] = json!("signInAgain");
    expected["problem"] = json!(
        "Your sign-in to Jira has ended. You have to sign in once more. Your tool settings are kept."
    );
    assert_eq!(services(&core, &cookie), all(&expected));
    assert_eq!(requests(&fake), before);
}

#[test]
fn an_account_is_one_line() {
    let (core, cookie, fake) = start_with_jira();
    fake.set_account("Mei Lin\nme@example.com\nLead", "https://a.example");
    fake.sign_in(&core, &cookie);
    assert_eq!(
        services(&core, &cookie)["services"][0]["account"],
        "Mei Lin"
    );
}

#[test]
fn refreshing() {
    let (core, cookie, fake) = start_with_jira();
    let refresh = || {
        let r = browser(&core, &cookie, "POST", "/api/services/refresh", Some("{}"));
        assert_eq!((r.status, r.json()), (202, json!({})));
    };
    refresh();
    fake.sign_in(&core, &cookie);
    // Had it asked while nobody was signed in, there would be more.
    assert_eq!(fake.seen(Step::List).len(), 1);

    fake.set_tools(vec![tool("new")]);
    let held = fake.hold(Step::List);
    refresh();
    held.reached();
    held.release();
    wait_until("the new list", || tools(&core).unwrap() == ["new"]);
}

#[test]
fn settings_are_kept() {
    let (mut core, cookie, _fake) = with_tools(&["a", "b", "c"].map(tool));
    let told = |core: &TestCore| events(core, &cookie);
    let row = |tool: &str, setting: &str| (tool.to_string(), setting.to_string());
    let before = told(&core);

    let now = change(&core, &cookie, json!({ "b": "off" }));
    let expected = json!({ "a": "allow", "b": "off", "c": "allow" });
    assert_eq!(shown(&now), expected);
    assert_eq!(rows(&core), [row("b", "off")]);
    assert_eq!(told(&core), before + 1);

    let all = json!({ "a": "ask", "b": "ask", "c": "off" });
    assert_eq!(shown(&change(&core, &cookie, all.clone())), all);
    assert_eq!(told(&core), before + 2);
    // The same again is no change.
    change(&core, &cookie, all);
    assert_eq!(told(&core), before + 2);

    let now = change(&core, &cookie, json!({ "a": "allow" }));
    let expected = json!({ "a": "allow", "b": "ask", "c": "off" });
    assert_eq!(shown(&now), expected);
    assert_eq!(rows(&core), [row("b", "ask"), row("c", "off")]);
    assert_eq!(told(&core), before + 3);

    core.restart_on_same_port();
    unlock(&core, &cookie);
    assert_eq!(shown(&services(&core, &cookie)["services"][0]), expected);
    assert_eq!(
        use_tool(&core, "jira_c", None),
        Called::Done(ToolOutcome::Err(TURNED_OFF.to_string()))
    );
    assert_eq!(use_tool(&core, "jira_b", None), Called::Ask);
}

#[test]
fn settings_that_are_refused() {
    let (core, cookie, _) = with_tools(&["a", "b"].map(tool));
    change(&core, &cookie, json!({ "b": "ask" }));
    let setting = "Each setting must be \"off\", \"ask\" or \"allow\".";
    let object = "\"set\" must be an object.";
    for (body, message) in [
        (
            json!({ "set": { "nope": "off" } }),
            "Jira has no tool \"nope\".",
        ),
        // Its name to the agents is not its name.
        (
            json!({ "set": { "jira_a": "off" } }),
            "Jira has no tool \"jira_a\".",
        ),
        (
            json!({ "set": { "a": "off", "nope": "off" } }),
            "Jira has no tool \"nope\".",
        ),
        (json!({ "set": { "a": "never" } }), setting),
        (json!({ "set": { "a": null } }), setting),
        (json!({ "set": { "a": "off", "b": 1 } }), setting),
        (json!({ "set": ["a"] }), object),
        (json!({}), object),
        (json!([]), "The body must be a JSON object."),
    ] {
        let r = put(&core, &cookie, "jira", &body);
        assert_error(&r, 400, "BAD_REQUEST", message);
    }
    let r = put(&core, &cookie, "nope", &json!({ "set": { "a": "off" } }));
    assert_error(&r, 404, "NOT_FOUND", "Not found.");
    let now = services(&core, &cookie);
    let expected = json!({ "a": "allow", "b": "ask" });
    assert_eq!(shown(&now["services"][0]), expected);
    assert_eq!(rows(&core), [("b".to_string(), "ask".to_string())]);
}

#[test]
fn a_new_setting_asks_again() {
    let (mut core, cookie, _fake) = with_each_setting();
    for tool in ["jira_ask", "jira_ask2"] {
        assert_eq!(use_tool(&core, tool, Some(Approved::Session)), done());
    }
    // `ask2` is sent along, but stays as it was.
    change(&core, &cookie, json!({ "ask": "allow", "ask2": "ask" }));
    change(&core, &cookie, json!({ "ask": "ask" }));
    for _ in 0..2 {
        assert_eq!(decide(&core, "jira_ask"), Decision::Ask);
        assert_eq!(decide(&core, "jira_ask2"), Decision::Go);
        core.restart();
    }
}

#[test]
fn settings_outlive_the_list() {
    let (core, cookie, fake) = with_tools(&["a", "b"].map(tool));
    change(&core, &cookie, json!({ "a": "off" }));
    let list = |names: &[&str]| {
        fake.set_tools(names.iter().map(|name| tool(name)).collect());
        core.state().services.refresh();
        wait_until("the new list", || tools(&core).unwrap() == names);
        services(&core, &cookie)["services"][0].clone()
    };
    assert_eq!(shown(&list(&["b"])), json!({ "b": "allow" }));
    let now = list(&["a", "b", "new"]);
    let expected = json!({ "a": "off", "b": "allow", "new": "allow" });
    assert_eq!(shown(&now), expected);
    assert_eq!(use_tool(&core, "jira_a", None), told(TURNED_OFF));
}

#[test]
fn settings_outlive_a_sign_in() {
    let (core, cookie, fake) = with_each_setting();
    use_tool(&core, "jira_ask", Some(Approved::Session));
    let before = services(&core, &cookie);
    assert_eq!(disconnect(&core, &cookie).status, 204);
    fake.sign_in(&core, &cookie);
    assert_eq!(services(&core, &cookie), before);
    assert_eq!(use_tool(&core, "jira_ask", None), Called::Ask);
    assert_eq!(use_tool(&core, "jira_off", None), told(TURNED_OFF));
}

#[test]
fn only_a_browser_signed_in_here() {
    let (core, cookie, fake) = with_tools(&[tool("a")]);
    let before = requests(&fake);
    let set = json!({ "set": { "a": "off" } }).to_string();
    let client_id = r#"{"clientId":"12.34"}"#;
    let requests_of = [
        ("GET", "/api/services", None),
        ("POST", "/api/services/refresh", Some("{}")),
        ("PUT", "/api/services/jira/tools", Some(set.as_str())),
        ("PUT", "/api/services/jira/app", Some(client_id)),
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
    assert_eq!(shown(&now["services"][0]), json!({ "a": "allow" }));
    assert_eq!(requests(&fake), before);
}

#[test]
fn signing_in_again_asks_again() {
    let (mut core, cookie, fake) = with_each_setting();
    use_tool(&core, "jira_ask", Some(Approved::Session));
    assert_eq!(decide(&core, "jira_ask"), Decision::Go);
    let given_before = given_names(&core);
    let settings = rows(&core);

    fake.set_tools(["ask", "new"].map(tool).to_vec());
    let held = fake.hold(Step::List);
    sign_in_only(&core, &cookie, &fake);
    held.reached();
    assert_eq!(decide(&core, "jira_ask"), Decision::Ask);
    assert_eq!(use_tool(&core, "jira_off", None), told(TURNED_OFF));
    assert_eq!(given_names(&core), given_before);
    held.release();
    wait_until("the new list", || {
        given_names(&core) == ["jira_ask", "jira_new"]
    });
    assert_eq!(rows(&core), settings);
    core.restart();
    assert_eq!(decide(&core, "jira_ask"), Decision::Ask);
}
