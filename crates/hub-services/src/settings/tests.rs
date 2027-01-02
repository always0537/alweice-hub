use hub_base::testing::{PASSWORD, PartCore, sign_in, wait_until};
use serde_json::json;

use super::*;
use crate::testing::one_service::{OneService, end_now};
use crate::testing::{FakeService, Step, requests, start, tool};
use crate::{Hooks, Service, ServicesState, SignedInAccount};

fn place() -> Place {
    Place {
        agent: "a1".to_string(),
        kind: "claude".to_string(),
        project: Some("p1".to_string()),
    }
}

fn jira(core: &PartCore<ServicesState, Hooks>) -> String {
    core.state().services.first_account("jira").unwrap()
}

fn asking() -> (PartCore<ServicesState, Hooks>, String, FakeService) {
    let fake = FakeService::start();
    fake.set_tools(vec![tool("write")]);
    let hooks = Hooks {
        services: Some(vec![fake.service()]),
        ..Hooks::default()
    };
    let core = start(hooks);
    core.set_password(PASSWORD);
    let cookie = sign_in(&core);
    fake.sign_in(&core, &cookie);
    let ask = BTreeMap::from([("write".to_string(), Setting::Ask)]);
    let jira = jira(&core);
    let set = core.state().services.set_tools(&jira, ask);
    core.rt.block_on(set).unwrap();
    (core, cookie, fake)
}

#[test]
fn an_answer_is_not_for_another_sign_in() {
    let (mut core, cookie, fake) = asking();
    let services = core.state().services.clone();

    let slot = services.first_slot("jira").unwrap();
    let number = || slot.sign_in().unwrap().number;
    let asked_with = number();
    fake.sign_in(&core, &cookie);
    assert_ne!(number(), asked_with);
    let allowed = Allowed {
        machine: "local".to_string(),
        session: "s1".to_string(),
        tool: "write".to_string(),
    };
    let allow = |sign_in| {
        let kept = services.allow(&slot, sign_in, allowed.clone());
        core.rt.block_on(kept).unwrap();
        services.decide("local", "s1", &place(), "jira_write")
    };
    assert_eq!(allow(asked_with), Decision::Ask);
    let (args, here) = (json!({}), place());
    let call = services.call_as("local", "s1", &here, "jira_write", args, None);
    assert_eq!(core.rt.block_on(call), Called::Ask);
    core.restart();
    let services = core.state().services.clone();
    let after = services.decide("local", "s1", &place(), "jira_write");
    assert_eq!(after, Decision::Ask);

    let slot = services.first_slot("jira").unwrap();
    let number = slot.sign_in().unwrap().number;
    let kept = services.allow(&slot, number, allowed.clone());
    core.rt.block_on(kept).unwrap();
    let after = services.decide("local", "s1", &place(), "jira_write");
    assert_eq!(after, Decision::Go);
    assert!(fake.calls().is_empty());
}

#[test]
fn off_while_the_permission_is_kept() {
    let (core, _, fake) = asking();
    let services = core.state().services.clone();
    let place = place();
    let args = json!({});
    let approved = Some(Approved::Session);
    let call = services.call_as("local", "s1", &place, "jira_write", args, approved);
    let jira = jira(&core);
    let off = Switch::Project {
        project: "p1".to_string(),
        kind: "claude".to_string(),
        on: Some(false),
    };
    let turn_off = services.set_switch(&jira, "local".to_string(), off);

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(1)
        .build()
        .unwrap();
    let (both_asked, wait) = std::sync::mpsc::channel();
    let (done, answer) = rt.block_on(async {
        tokio::task::spawn_blocking(move || wait.recv());
        let release = async { both_asked.send(()).unwrap() };
        let (done, answer, ()) = tokio::join!(turn_off, call, release);
        (done, answer)
    });
    assert_eq!(done, Ok(()));
    let off = "The user turned Jira off for this session in Alweice Hub.";
    assert_eq!(answer, Called::Done(ToolOutcome::Err(off.to_string())));
    assert!(fake.calls().is_empty());
    let slot = services.first_slot("jira").unwrap();
    assert_eq!(lock(&slot.known).allowed.len(), 1);
}

#[test]
fn signing_in_again_forgets_what_was_allowed() {
    let (mut core, cookie, fake) = asking();
    let services = core.state().services.clone();
    let (args, here) = (json!({}), place());
    let approved = Some(Approved::Session);
    let call = services.call_as("local", "s1", &here, "jira_write", args, approved);
    let answer = core.rt.block_on(call);
    assert!(matches!(answer, Called::Done(_)), "{answer:?}");
    let decide = |services: &Services| services.decide("local", "s1", &place(), "jira_write");
    assert_eq!(decide(&services), Decision::Go);

    fake.sign_in(&core, &cookie);
    assert_eq!(decide(&services), Decision::Ask);
    core.restart();
    assert_eq!(decide(&core.state().services), Decision::Ask);
    assert_eq!(fake.calls().len(), 1);
}

#[test]
fn off_for_an_agent_whatever_was_approved() {
    let (core, _, fake) = asking();
    let services = core.state().services.clone();
    let place = place();
    let jira = jira(&core);
    let turn = |on: bool| {
        let agent = place.agent.clone();
        let switch = Switch::Agent { agent, on };
        let set = services.set_switch(&jira, "local".to_string(), switch);
        core.rt.block_on(set).unwrap();
    };
    let call = |approved| {
        let call = services.call_as("local", "s1", &place, "jira_write", json!({}), approved);
        core.rt.block_on(call)
    };
    turn(false);
    let off = "The user turned Jira off for this session in Alweice Hub.";
    let off = Called::Done(ToolOutcome::Err(off.to_string()));
    for approved in [None, Some(Approved::Once), Some(Approved::Session)] {
        assert_eq!(call(approved), off, "{approved:?}");
    }
    turn(true);
    assert_eq!(call(None), Called::Ask);
    assert!(fake.calls().is_empty());
}

#[test]
fn names_that_are_no_tool() {
    let (core, _, _) = asking();
    let services = &core.state().services;
    for name in ["jira_nope", "jira", "nope_write", "write"] {
        let decision = services.decide("local", "s1", &place(), name);
        let refused = Decision::Refused(format!("Unknown tool: {name}"));
        assert_eq!(decision, refused);
    }
}

const JIRA_OFF: &str = "The user turned Jira off for this session in Alweice Hub.";
const NOT_CONNECTED: &str =
    "Jira is not connected. Ask the user to connect it in Alweice Hub, Settings, Services.";
const SIGN_IN_AGAIN: &str =
    "Alweice Hub has to be signed in to Jira again. Ask the user to do it in Settings, Services.";
const IN_SESSION: Option<Approved> = Some(Approved::Session);

fn with_tools(names: &[&str]) -> OneService {
    let one = OneService::jira();
    set_list(&one.fake, names);
    one.sign_in_and_list();
    one
}

fn set_list(fake: &FakeService, names: &[&str]) {
    fake.set_tools(names.iter().map(|name| tool(name)).collect());
}

fn with_each_setting() -> OneService {
    let one = with_tools(&["off", "ask", "ask2", "allow"]);
    let ask = Setting::Ask;
    set(&one, &[("off", Setting::Off), ("ask", ask), ("ask2", ask)]);
    one
}

fn try_set(one: &OneService, service: &str, tools: &[(&str, Setting)]) -> Result<(), NotSet> {
    let set = tools.iter().map(|(tool, to)| (tool.to_string(), *to));
    let services = one.services();
    let account = services.first_account(service).unwrap_or_default();
    let set = services.set_tools(&account, set.collect());
    one.core.rt.block_on(set)
}

fn set(one: &OneService, tools: &[(&str, Setting)]) {
    try_set(one, "jira", tools).unwrap();
}

fn turn_on_machine(one: &OneService, machine: &str, switch: Switch) {
    let services = one.services();
    let account = one.slot().id.clone();
    let set = services.set_switch(&account, machine.to_string(), switch);
    one.core.rt.block_on(set).unwrap();
}

fn turn_agent(one: &OneService, agent: &str, on: bool) {
    let agent = agent.to_string();
    turn_on_machine(one, "local", Switch::Agent { agent, on });
}

fn of_project(kind: &str, on: Option<bool>) -> Switch {
    let (project, kind) = ("p1".to_string(), kind.to_string());
    Switch::Project { project, kind, on }
}

fn turn_project(one: &OneService, kind: &str, on: Option<bool>) {
    turn_on_machine(one, "local", of_project(kind, on));
}

fn outside_projects() -> Place {
    Place {
        project: None,
        ..place()
    }
}

fn given_at(one: &OneService, machine: &str, place: &Place) -> Vec<String> {
    let tools = one.services().tools(machine, place).into_iter();
    tools.map(|tool| tool.name).collect()
}

fn given(one: &OneService) -> Vec<String> {
    given_at(one, "local", &place())
}

fn call_in(
    one: &OneService,
    (machine, session): (&str, &str),
    tool: &str,
    approved: Option<Approved>,
) -> Called {
    let (services, place) = (one.services(), place());
    let args = json!({ "a": [1] });
    let call = services.call_as(machine, session, &place, tool, args, approved);
    one.core.rt.block_on(call)
}

fn use_tool(one: &OneService, tool: &str, approved: Option<Approved>) -> Called {
    call_in(one, ("local", "s1"), tool, approved)
}

fn decide(one: &OneService, tool: &str) -> Decision {
    one.services().decide("local", "s1", &place(), tool)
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

fn refused(text: &str) -> Decision {
    Decision::Refused(text.to_string())
}

fn view(slot: &Slot) -> Value {
    serde_json::to_value(slot.view()).unwrap()
}

fn shown(one: &OneService) -> Value {
    let view = view(&one.slot());
    let tools = view["tools"].as_array().unwrap().iter();
    let pairs = tools.map(|tool| (tool["name"].as_str().unwrap(), tool["setting"].clone()));
    pairs.collect()
}

fn switches(one: &OneService) -> Value {
    view(&one.slot())["switches"].take()
}

fn rows(one: &OneService) -> Vec<(String, String)> {
    let db = one.core.db();
    let sql = "SELECT tool, setting FROM service_tools ORDER BY tool";
    let mut sql = db.prepare(sql).unwrap();
    let rows = sql.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    rows.map(Result::unwrap).collect()
}

fn row(tool: &str, setting: &str) -> (String, String) {
    (tool.to_string(), setting.to_string())
}

fn tools_called(fake: &FakeService) -> Vec<String> {
    fake.calls().into_iter().map(|call| call.tool).collect()
}

#[test]
fn once_is_once() {
    let one = with_each_setting();
    assert_eq!(use_tool(&one, "jira_ask", Some(Approved::Once)), done());
    assert_eq!(use_tool(&one, "jira_ask", None), Called::Ask);
    assert_eq!(one.fake.calls().len(), 1);
}

#[test]
fn allowed_for_the_session() {
    let mut one = with_each_setting();
    assert_eq!(use_tool(&one, "jira_ask", IN_SESSION), done());
    let others = |one: &OneService| {
        for elsewhere in [("local", "s2"), ("m1", "s1")] {
            let asked = call_in(one, elsewhere, "jira_ask", None);
            assert_eq!(asked, Called::Ask, "{elsewhere:?}");
        }
        assert_eq!(use_tool(one, "jira_ask2", None), Called::Ask);
    };
    assert_eq!(use_tool(&one, "jira_ask", None), done());
    others(&one);
    one.core.restart();
    assert_eq!(use_tool(&one, "jira_ask", None), done());
    others(&one);
    assert_eq!(one.fake.calls().len(), 3);
}

#[test]
fn a_permission_that_cannot_be_kept_does_nothing() {
    let one = with_each_setting();
    let drop = "DROP TABLE service_allowed";
    one.core.db().execute(drop, []).unwrap();
    let text =
        "Nothing was done: Alweice Hub could not save that the user allowed this. Try again.";
    assert_eq!(use_tool(&one, "jira_ask2", IN_SESSION), told(text));
    assert_eq!(use_tool(&one, "jira_ask2", None), Called::Ask);
    assert!(one.fake.calls().is_empty());
}

#[test]
fn allowing_the_session_decides_the_same_tool() {
    let one = with_each_setting();
    for tool in ["jira_ask", "jira_ask2"] {
        assert_eq!(use_tool(&one, tool, None), Called::Ask);
    }
    let mut changed = one.services().changed();
    assert_eq!(use_tool(&one, "jira_ask", IN_SESSION), done());
    assert!(changed.has_changed().unwrap());
    changed.mark_unchanged();
    assert_eq!(decide(&one, "jira_ask"), Decision::Go);
    assert_eq!(decide(&one, "jira_ask2"), Decision::Ask);
    assert_eq!(use_tool(&one, "jira_ask", None), done());
    assert_eq!(tools_called(&one.fake), ["ask", "ask"]);
}

#[test]
fn approval_does_not_beat_off() {
    let one = with_each_setting();
    assert_eq!(use_tool(&one, "jira_ask", None), Called::Ask);
    set(&one, &[("ask", Setting::Off)]);
    for approved in [Approved::Once, Approved::Session] {
        let answer = use_tool(&one, "jira_ask", Some(approved));
        assert_eq!(answer, told(TURNED_OFF), "{approved:?}");
    }
    assert!(one.fake.calls().is_empty());
    set(&one, &[("ask", Setting::Ask)]);
    assert_eq!(use_tool(&one, "jira_ask", None), Called::Ask);
}

#[test]
fn a_new_setting_asks_again() {
    let mut one = with_each_setting();
    for tool in ["jira_ask", "jira_ask2"] {
        assert_eq!(use_tool(&one, tool, IN_SESSION), done());
    }
    set(&one, &[("ask", Setting::Allow), ("ask2", Setting::Ask)]);
    set(&one, &[("ask", Setting::Ask)]);
    for _ in 0..2 {
        assert_eq!(decide(&one, "jira_ask"), Decision::Ask);
        assert_eq!(decide(&one, "jira_ask2"), Decision::Go);
        one.core.restart();
    }
}

#[test]
fn off_works_at_once() {
    let one = with_tools(&["read", "write"]);
    assert_eq!(given(&one), ["jira_read", "jira_write"]);
    set(&one, &[("read", Setting::Off)]);
    assert_eq!(use_tool(&one, "jira_read", None), told(TURNED_OFF));
    one.sign_out();
    assert_eq!(use_tool(&one, "jira_write", None), told(NOT_CONNECTED));
    assert!(one.fake.calls().is_empty());
}

#[test]
fn a_start_gets_what_is_on_by_then() {
    let one = with_tools(&["read", "write"]);
    set(&one, &[("write", Setting::Off)]);
    assert_eq!(given(&one), ["jira_read"]);
    set(&one, &[("write", Setting::Allow)]);
    assert_eq!(given(&one), ["jira_read", "jira_write"]);
    turn_agent(&one, "a1", false);
    assert!(given(&one).is_empty());
    turn_agent(&one, "a1", true);
    assert_eq!(given(&one), ["jira_read", "jira_write"]);
}

#[test]
fn deciding_does_nothing() {
    let mut one = with_each_setting();
    use_tool(&one, "jira_ask2", IN_SESSION);
    one.core.restart();
    let before = requests(&one.fake);
    assert_eq!(decide(&one, "jira_allow"), Decision::Go);
    assert_eq!(decide(&one, "jira_off"), refused(TURNED_OFF));
    assert_eq!(decide(&one, "jira_ask"), Decision::Ask);
    assert_eq!(decide(&one, "jira_ask2"), Decision::Go);
    let unknown = refused("Unknown tool: jira_nope");
    assert_eq!(decide(&one, "jira_nope"), unknown);
    assert_eq!(requests(&one.fake), before);

    one.end_sign_in();
    let before = requests(&one.fake);
    for name in ["jira_allow", "jira_ask", "jira_off"] {
        assert_eq!(decide(&one, name), refused(SIGN_IN_AGAIN), "{name}");
    }
    assert_eq!(requests(&one.fake), before);
    one.sign_out();
    assert_eq!(decide(&one, "jira_ask"), refused(NOT_CONNECTED));
    assert_eq!(one.fake.calls().len(), 1);
}

#[test]
fn the_first_reason_is_told() {
    let one = with_each_setting();
    let expect = |tool: &str, why: &str| {
        assert_eq!(use_tool(&one, tool, None), told(why), "{tool}");
        assert_eq!(decide(&one, tool), refused(why), "{tool}");
    };
    expect("jira_nope", "Unknown tool: jira_nope");
    expect("jira_off", TURNED_OFF);

    turn_agent(&one, "a1", false);
    let all = ["jira_nope", "jira_off", "jira_ask", "jira_allow"];
    all.into_iter().for_each(|tool| expect(tool, JIRA_OFF));
    expect("other_tool", "Unknown tool: other_tool");
    one.end_sign_in();
    all.into_iter().for_each(|tool| expect(tool, SIGN_IN_AGAIN));
    one.sign_out();
    all.into_iter().for_each(|tool| expect(tool, NOT_CONNECTED));
    assert!(one.fake.calls().is_empty());
}

#[test]
fn changes_are_counted() {
    let one = OneService::jira();
    let changed = one.services().changed();
    let count = || *changed.borrow();
    one.sign_out();
    assert_eq!(count(), 0);
    one.sign_in_and_list();
    assert_eq!(count(), 1);
    one.sign_in_and_list();
    assert_eq!(count(), 2);

    let ask = ("getJiraIssue", Setting::Ask);
    set(&one, &[ask]);
    assert_eq!(count(), 3);
    set(&one, &[ask]);
    set(&one, &[ask, ("createJiraIssue", Setting::Allow)]);
    set(&one, &[]);
    assert_eq!(count(), 3);

    let name = "jira_getJiraIssue";
    use_tool(&one, name, Some(Approved::Once));
    assert_eq!(count(), 3);
    use_tool(&one, name, IN_SESSION);
    assert_eq!(count(), 4);
    use_tool(&one, name, IN_SESSION);
    one.fake.expire();
    assert_eq!(use_tool(&one, name, None), done());
    assert_eq!(count(), 4);

    one.end_sign_in();
    assert_eq!(count(), 5);
    one.sign_out();
    assert_eq!(count(), 6);
}

#[test]
fn only_what_is_there_can_be_set() {
    let one = with_tools(&["a", "b"]);
    set(&one, &[("b", Setting::Ask)]);
    let off = Setting::Off;
    let no_tool = |name: &str| Err(NotSet::NoTool(name.to_string()));
    assert_eq!(try_set(&one, "nope", &[("a", off)]), Err(NotSet::NoAccount));
    for name in ["nope", "jira_a"] {
        assert_eq!(try_set(&one, "jira", &[(name, off)]), no_tool(name));
    }
    let one_of_two = try_set(&one, "jira", &[("a", off), ("nope", off)]);
    assert_eq!(one_of_two, no_tool("nope"));
    assert_eq!(shown(&one), json!({ "a": "allow", "b": "ask" }));
    assert_eq!(rows(&one), [row("b", "ask")]);
    set(&one, &[("a", off)]);
    assert_eq!(rows(&one), [row("a", "off"), row("b", "ask")]);
}

#[test]
fn settings_are_kept() {
    let mut one = with_tools(&["a", "b", "c"]);
    let before = one.told();
    set(&one, &[("b", Setting::Off)]);
    let expected = json!({ "a": "allow", "b": "off", "c": "allow" });
    assert_eq!(shown(&one), expected);
    assert_eq!(rows(&one), [row("b", "off")]);
    assert_eq!(one.told(), before + 1);

    let (ask, off) = (Setting::Ask, Setting::Off);
    for _ in 0..2 {
        set(&one, &[("a", ask), ("b", ask), ("c", off)]);
        let expected = json!({ "a": "ask", "b": "ask", "c": "off" });
        assert_eq!(shown(&one), expected);
        assert_eq!(one.told(), before + 2);
    }

    set(&one, &[("a", Setting::Allow)]);
    let expected = json!({ "a": "allow", "b": "ask", "c": "off" });
    assert_eq!(shown(&one), expected);
    assert_eq!(rows(&one), [row("b", "ask"), row("c", "off")]);
    assert_eq!(one.told(), before + 3);

    one.core.restart();
    assert_eq!(shown(&one), expected);
    assert_eq!(use_tool(&one, "jira_c", None), told(TURNED_OFF));
    assert_eq!(use_tool(&one, "jira_b", None), Called::Ask);
}

#[test]
fn settings_outlive_the_list() {
    let one = with_tools(&["a", "b"]);
    set(&one, &[("a", Setting::Off)]);
    let list = |names: &[&str]| {
        set_list(&one.fake, names);
        one.services().refresh();
        wait_until("the new list", || {
            let known = one.slot().sign_in().unwrap().tools.unwrap();
            known.iter().map(|tool| &tool["name"]).eq(names)
        });
        shown(&one)
    };
    assert_eq!(list(&["b"]), json!({ "b": "allow" }));
    let expected = json!({ "a": "off", "b": "allow", "new": "allow" });
    assert_eq!(list(&["a", "b", "new"]), expected);
    assert_eq!(use_tool(&one, "jira_a", None), told(TURNED_OFF));
}

#[test]
fn settings_outlive_a_sign_in() {
    let one = with_each_setting();
    use_tool(&one, "jira_ask", IN_SESSION);
    let before = view(&one.slot());
    one.sign_out();
    one.sign_in_and_list();
    assert_eq!(view(&one.slot()), before);
    assert_eq!(use_tool(&one, "jira_ask", None), Called::Ask);
    assert_eq!(use_tool(&one, "jira_off", None), told(TURNED_OFF));
}

#[test]
fn the_names_agents_see() {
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
    let one = with_tools(&names);
    let fits = format!("jira_{fits}");
    let expected = ["jira_plain", "jira_done", &fits, "jira_jira-x"];
    assert_eq!(given(&one), expected);

    let noted = |name: &str| {
        let line = format!("service jira: the agents do not get the tool \"{name}\"");
        one.log().matches(&line).count()
    };
    let left_out = [too_long.as_str(), "a.b", "same", "jira_same"];
    assert_eq!(left_out.map(noted), [1; 4]);
    assert_eq!(noted("plain"), 0);
    for name in left_out {
        let name = format!("jira_{}", name.trim_start_matches("jira_"));
        let unknown = told(&format!("Unknown tool: {name}"));
        assert_eq!(use_tool(&one, &name, None), unknown);
    }
    assert!(one.fake.calls().is_empty());

    assert_eq!(use_tool(&one, "jira_done", None), done());
    assert_eq!(use_tool(&one, "jira_plain", None), done());
    assert_eq!(tools_called(&one.fake), ["jira_done", "plain"]);

    set_list(&one.fake, &[names.as_slice(), &["last"]].concat());
    one.services().refresh();
    wait_until("the new list", || given(&one).len() == 5);
    assert_eq!(left_out.map(noted), [1; 4]);
}

#[test]
fn a_short_prefix() {
    let one = OneService::start(|fake| Service {
        id: "x".to_string(),
        name: "X".to_string(),
        tool_prefix: Some("y".to_string()),
        ..fake.service()
    });
    set_list(&one.fake, &["a", "y_b", "x_c", "a.b"]);
    one.sign_in_and_list();
    assert_eq!(given(&one), ["y_a", "y_b", "y_x_c"]);
    let logged = "service x: the agents do not get the tool \"a.b\"";
    assert!(one.log().contains(logged));

    for name in ["y_a", "y_b", "y_x_c"] {
        assert_eq!(use_tool(&one, name, None), done());
    }
    assert_eq!(tools_called(&one.fake), ["a", "y_b", "x_c"]);
    for name in ["x_a", "x_c"] {
        let unknown = told(&format!("Unknown tool: {name}"));
        assert_eq!(use_tool(&one, name, None), unknown);
    }

    let refused = try_set(&one, "x", &[("y_a", Setting::Off)]);
    assert_eq!(refused, Err(NotSet::NoTool("y_a".to_string())));
    try_set(&one, "x", &[("a", Setting::Off)]).unwrap();
    assert_eq!(rows(&one), [row("a", "off")]);
    assert_eq!(use_tool(&one, "y_a", None), told(TURNED_OFF));
    assert_eq!(given(&one), ["y_b", "y_x_c"]);
    assert_eq!(one.fake.calls().len(), 3);
}

fn with_wiki() -> (OneService, FakeService) {
    let wiki = FakeService::start();
    let service = Service {
        id: "wiki".to_string(),
        name: "Wiki".to_string(),
        ..wiki.service()
    };
    let one = OneService::start_with(Hooks::default(), vec![service], FakeService::service);
    (one, wiki)
}

#[test]
fn two_services_do_not_touch_each_other() {
    let (one, wiki) = with_wiki();
    for fake in [&one.fake, &wiki] {
        set_list(fake, &["off", "ask", "allow"]);
    }
    let slots = ["jira", "wiki"].map(|id| one.services().first_slot(id).unwrap());
    let [jira_shown, wiki_shown] = slots.each_ref().map(|slot| || view(slot));
    let jira_off = jira_shown();
    one.sign_in_to("wiki", &wiki);
    assert_eq!(jira_shown(), jira_off);
    let changed = [("off", Setting::Off), ("ask", Setting::Ask)];
    try_set(&one, "wiki", &changed).unwrap();
    use_tool(&one, "wiki_ask", IN_SESSION);

    let wiki_before = wiki_shown();
    let wiki_is_as_before = |after: &str| {
        assert_eq!(wiki_shown(), wiki_before, "{after}");
        let names = given(&one).into_iter();
        let names: Vec<_> = names.filter(|name| name.starts_with("wiki_")).collect();
        assert_eq!(names, ["wiki_ask", "wiki_allow"], "{after}");
        assert_eq!(use_tool(&one, "wiki_off", None), told(TURNED_OFF));
        for name in ["wiki_ask", "wiki_allow"] {
            let calls = wiki.calls().len();
            assert_eq!(use_tool(&one, name, None), done(), "{after}: {name}");
            assert_eq!(wiki.calls().len(), calls + 1, "{after}: {name}");
        }
    };

    one.sign_in_and_list();
    wiki_is_as_before("signing in");
    set(&one, &[("allow", Setting::Off), ("ask", Setting::Ask)]);
    wiki_is_as_before("changing tools");
    turn_agent(&one, "a1", false);
    assert!(given(&one).iter().all(|name| name.starts_with("wiki_")));
    wiki_is_as_before("turning it off for an agent");
    one.end_sign_in();
    wiki_is_as_before("the end of the sign-in");
    one.sign_out();
    wiki_is_as_before("signing out");
    assert!(one.fake.calls().is_empty());
}

#[test]
fn the_tools_of_an_agent() {
    let (one, wiki) = with_wiki();
    set_list(&one.fake, &["a"]);
    set_list(&wiki, &["b"]);
    one.sign_in_and_list();
    one.sign_in_to("wiki", &wiki);
    let both = ["jira_a", "wiki_b"];
    let here = |place: &Place| given_at(&one, "local", place);
    let other_agent = Place {
        agent: "a2".to_string(),
        ..outside_projects()
    };
    assert_eq!(here(&place()), both);

    turn_agent(&one, "a1", false);
    assert_eq!(here(&place()), ["wiki_b"]);
    assert_eq!(here(&other_agent), both);
    assert_eq!(given_at(&one, "m1", &place()), both);
    turn_project(&one, "claude", Some(true));
    assert_eq!(here(&place()), both);
    assert_eq!(here(&outside_projects()), ["wiki_b"]);

    turn_agent(&one, "a1", true);
    turn_project(&one, "claude", Some(false));
    assert_eq!(here(&place()), ["wiki_b"]);
    assert_eq!(here(&outside_projects()), both);
    let there = one.services().decide("m1", "s1", &place(), "jira_a");
    assert_eq!(there, Decision::Go);
    assert_eq!(decide(&one, "wiki_b"), Decision::Go);
}

#[test]
fn whether_projects_have_switches() {
    let one = OneService::jira();
    let has = |machine: &str| one.services().has_project_switches(machine);
    turn_agent(&one, "a1", false);
    assert!(!has("local"));
    turn_project(&one, "claude", Some(false));
    assert!(has("local") && !has("m1"));
    turn_project(&one, "claude", None);
    assert!(!has("local"));
}

#[test]
fn setting_the_switches() {
    let one = OneService::jira();
    let local = |switches: Value| json!({ "local": switches });
    assert_eq!(switches(&one), json!({}));

    turn_agent(&one, "b", false);
    let expected = local(json!({ "agents": { "b": false }, "projects": {} }));
    assert_eq!(switches(&one), expected);
    turn_agent(&one, "a", false);
    let expected = local(json!({ "agents": { "a": false, "b": false }, "projects": {} }));
    assert_eq!(switches(&one), expected);
    turn_agent(&one, "b", true);
    turn_agent(&one, "a", true);
    assert_eq!(switches(&one), json!({}));

    for (kind, on, kinds) in [
        ("codex", Some(true), json!({ "codex": true })),
        (
            "claude",
            Some(false),
            json!({ "claude": false, "codex": true }),
        ),
        (
            "codex",
            Some(false),
            json!({ "claude": false, "codex": false }),
        ),
        ("codex", None, json!({ "claude": false })),
    ] {
        turn_project(&one, kind, on);
        let expected = local(json!({ "agents": {}, "projects": { "p1": kinds } }));
        assert_eq!(switches(&one), expected);
    }

    let off = Switch::Agent {
        agent: "a".to_string(),
        on: false,
    };
    turn_on_machine(&one, "m1", off);
    let there = json!({ "agents": { "a": false }, "projects": {} });
    assert_eq!(switches(&one)["m1"], there);
    turn_project(&one, "claude", None);
    assert_eq!(switches(&one), json!({ "m1": there }));
    assert_eq!(one.count("service_projects"), 0);
    assert_eq!(one.count("service_agents"), 1);
    assert!(one.fake.seen(Step::Probe).is_empty());
}

#[test]
fn the_switches_stay() {
    let mut one = with_tools(&["allow"]);
    turn_agent(&one, "a1", false);
    turn_project(&one, "claude", Some(true));
    turn_on_machine(&one, "m1", of_project("codex", Some(false)));
    let expected = json!({
        "local": { "agents": { "a1": false }, "projects": { "p1": { "claude": true } } },
        "m1": { "agents": {}, "projects": { "p1": { "codex": false } } },
    });
    assert_eq!(switches(&one), expected);

    one.core.restart();
    assert_eq!(switches(&one), expected);
    one.sign_out();
    assert_eq!(switches(&one), expected);
    one.sign_in_and_list();
    assert_eq!(switches(&one), expected);
    let services = one.services();
    let outside = services.decide("local", "s1", &outside_projects(), "jira_allow");
    assert_eq!(outside, refused(JIRA_OFF));
    assert_eq!(decide(&one, "jira_allow"), Decision::Go);
}

#[test]
fn a_change_of_a_switch_is_told() {
    let one = OneService::jira();
    let changed = one.services().changed();
    let mut expected = 0;
    let mut check = |changes: u64, what: &str| {
        expected += changes;
        let now = (*changed.borrow(), one.told());
        assert_eq!(now, (expected, expected), "{what}");
    };
    turn_agent(&one, "a1", true);
    check(0, "an agent that was on");
    for (on, changes) in [(false, 1), (false, 0), (true, 1), (true, 0)] {
        turn_agent(&one, "a1", on);
        check(changes, "an agent");
    }
    for (on, changes) in [
        (None, 0),
        (Some(true), 1),
        (Some(true), 0),
        (Some(false), 1),
        (None, 1),
        (None, 0),
    ] {
        turn_project(&one, "claude", on);
        check(changes, "a project");
    }
}

#[test]
fn off_for_an_agent_there() {
    let (core, _, fake) = asking();
    let services = core.state().services.clone();
    let jira = jira(&core);
    let turn = |switch: Switch| {
        let set = services.set_switch(&jira, "b".to_string(), switch);
        core.rt.block_on(set).unwrap();
    };
    let is_on = |machine: &str, place: &Place| {
        let given = services.given(machine);
        assert_eq!(given.len(), 1);
        assert_eq!(given[0].tools.len(), 1);
        let on = given[0].switches.is_on(place);
        let off = "The user turned Jira off for this session in Alweice Hub.";
        let expected = match on {
            true => Decision::Ask,
            false => Decision::Refused(off.to_string()),
        };
        assert_eq!(
            services.decide(machine, "s1", place, "jira_write"),
            expected
        );
        on
    };
    let another_agent = Place {
        agent: "a2".to_string(),
        ..place()
    };
    let another_folder = Place {
        project: None,
        ..place()
    };
    let another_kind = Place {
        kind: "codex".to_string(),
        ..place()
    };
    let agent = |on| Switch::Agent {
        agent: "a1".to_string(),
        on,
    };
    turn(agent(false));
    assert!(!is_on("b", &place()));
    assert!(is_on("b", &another_agent));
    assert!(is_on("local", &place()));
    turn(agent(true));
    assert!(is_on("b", &place()));

    turn(Switch::Project {
        project: "p1".to_string(),
        kind: "claude".to_string(),
        on: Some(false),
    });
    assert!(!is_on("b", &place()));
    assert!(is_on("b", &another_folder));
    assert!(is_on("b", &another_kind));
    assert!(is_on("local", &place()));
    assert!(fake.calls().is_empty());
}

fn with_two_of_each() -> (OneService, FakeService, [Arc<Slot>; 4]) {
    let (mut one, wiki) = with_wiki();
    for service in ["jira", "wiki"] {
        one.add_account(service, "second");
    }
    let slots = one.services().slots().try_into().ok().unwrap();
    (one, wiki, slots)
}

fn tools_off(slot: &Slot) {
    let mut known = lock(&slot.known);
    let names = known.list().to_vec().into_iter();
    let off = names.map(|tool| (tool["name"].as_str().unwrap().to_string(), Setting::Off));
    known.settings = off.collect();
}

#[test]
fn which_accounts_are_given() {
    let (one, wiki, slots) = with_two_of_each();
    let given = || {
        let given = one.services().given("local").into_iter();
        let given = given.map(|given| {
            let has_tools = !given.tools.is_empty();
            (
                given.service,
                given.account.name,
                given.account.id,
                has_tools,
            )
        });
        given.collect::<Vec<_>>()
    };
    let expected = |at: usize, name: &str, has_tools: bool| {
        let slot = &slots[at];
        let (service, name) = (slot.service.id.clone(), name.to_string());
        (service, name, slot.id.clone(), has_tools)
    };
    assert_eq!(given(), []);
    for at in [3, 1, 0, 2] {
        let person = at.to_string();
        let fake = if at < 2 { &one.fake } else { &wiki };
        fake.set_person(&person, "Mei Lin");
        one.sign_in_slot(&slots[at], fake);
    }
    let of_wiki = [expected(2, "main", true), expected(3, "second", true)];
    let of_jira = [expected(0, "main", true), expected(1, "second", true)];
    assert_eq!(given(), [of_jira, of_wiki.clone()].concat());

    one.sign_out();
    end_now(&slots[1]);
    tools_off(&slots[2]);
    let [_, second] = of_wiki;
    let left = [
        expected(1, "second", true),
        expected(2, "main", false),
        second,
    ];
    assert_eq!(given(), left);

    let jira = one.services().given("local").remove(0);
    assert_eq!(
        (jira.service_name.as_str(), jira.about.as_str()),
        ("Jira", "")
    );
    assert!(!jira.switches.starts_on);
}

#[test]
fn which_accounts_have_a_sign_in() {
    let mut one = OneService::signed_in();
    let sign_ins = |one: &OneService| one.services().sign_ins("jira");
    let signed_in = |slot: &Slot, name: Option<&str>| SignedInAccount {
        id: slot.id.clone(),
        name: name.map(str::to_string),
        number: slot.sign_in().unwrap().number,
    };
    assert_eq!(sign_ins(&one), [signed_in(&one.slot(), None)]);

    let second = one.add_account("jira", "second");
    let first = one.slot();
    assert_eq!(sign_ins(&one), [signed_in(&first, Some("main"))]);
    one.fake.set_person("2", "Ana Diaz");
    one.sign_in_slot(&second, &one.fake);
    let both = [
        signed_in(&first, Some("main")),
        signed_in(&second, Some("second")),
    ];
    assert_eq!(sign_ins(&one), both);
    end_now(&first);
    assert_eq!(sign_ins(&one), both[1..]);
    assert_eq!(one.services().sign_ins("nope"), []);
}

#[test]
fn an_agent_is_kept_when_it_differs_from_the_start() {
    let mut one = OneService::jira();
    let id = one.add_account("jira", "second").id.clone();
    for (slot, starts_on) in [(one.slot().id.clone(), true), (id, false)] {
        let turn = |one: &OneService, agent: &str, on: bool| {
            let (services, agent) = (one.services(), agent.to_string());
            let switch = Switch::Agent { agent, on };
            let set = services.set_switch(&slot, "local".to_string(), switch);
            one.core.rt.block_on(set).unwrap();
        };
        let kept = |one: &OneService| {
            lock(&one.services().slot(&slot).unwrap().known)
                .switches
                .clone()
        };
        turn(&one, "a1", starts_on);
        assert_eq!(kept(&one), BTreeMap::new());
        turn(&one, "a1", !starts_on);
        turn(&one, "a2", !starts_on);
        turn(&one, "a2", starts_on);
        let expected = ServiceSwitches {
            agents: [("a1".to_string(), !starts_on)].into(),
            ..ServiceSwitches::starting(starts_on)
        };
        let expected = BTreeMap::from([("local".to_string(), expected)]);
        for _ in 0..2 {
            assert_eq!(kept(&one), expected);
            one.core.restart();
        }
        let is_on = |agent: &str| {
            let place = Place {
                agent: agent.to_string(),
                ..place()
            };
            lock(&one.services().slot(&slot).unwrap().known).is_on("local", &place)
        };
        assert_eq!(["a1", "a2"].map(is_on), [!starts_on, starts_on]);
    }
}
