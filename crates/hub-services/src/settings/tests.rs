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

/// Signed in to a service with the tool `write`, which is asked about; and the browser's cookie.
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

/// What the user allowed for the session was for the account they were asked with.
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

    // With the sign-in there is, it is kept.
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

    // One thread does the work of the database, in the order it was asked. It waits until the switch
    // has asked, and then the call, which was decided with the service still on.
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
    // It was past the first decision.
    let slot = services.slot("jira").unwrap();
    assert_eq!(lock(&slot.known).allowed.len(), 1);
}
