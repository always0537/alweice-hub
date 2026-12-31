use hub_base::paths::PathRules;
use hub_base::testing::{PASSWORD, PartCore, sign_in};
use serde_json::json;

use super::*;
use crate::testing::{FakeService, migrations, tool};
use crate::{Deps, Hooks, ServicesState, assemble, rules};

fn place() -> Place {
    Place {
        agent: "a1".to_string(),
        kind: "claude".to_string(),
        project: Some("p1".to_string()),
    }
}

fn asking() -> (PartCore<ServicesState, Hooks>, String, FakeService) {
    let fake = FakeService::start();
    fake.set_tools(vec![tool("write")]);
    let hooks = Hooks {
        services: Some(vec![fake.service()]),
        ..Hooks::default()
    };
    let core = PartCore::start(
        PathRules::new(rules()),
        migrations(),
        hooks,
        |env, hooks| {
            let env = env.clone();
            Box::pin(async move { assemble(&env, Deps::for_test(), hooks).await })
        },
    );
    core.set_password(PASSWORD);
    let cookie = sign_in(&core);
    fake.sign_in(&core, &cookie);
    let ask = BTreeMap::from([("write".to_string(), Setting::Ask)]);
    let set = core.state().services.set_tools("jira", ask);
    core.rt.block_on(set).unwrap();
    (core, cookie, fake)
}

#[test]
fn an_answer_is_not_for_another_sign_in() {
    let (mut core, cookie, fake) = asking();
    let services = core.state().services.clone();

    let slot = services.slot("jira").unwrap();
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

    let slot = services.slot("jira").unwrap();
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
    let off = Switch::Project {
        project: "p1".to_string(),
        kind: "claude".to_string(),
        on: Some(false),
    };
    let turn_off = services.set_switch("jira", "local".to_string(), off);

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
    let slot = services.slot("jira").unwrap();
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
    let turn = |on: bool| {
        let agent = place.agent.clone();
        let switch = Switch::Agent { agent, on };
        let set = services.set_switch("jira", "local".to_string(), switch);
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
