use hub_base::paths::PathRules;
use hub_base::testing::{PASSWORD, PartCore, sign_in};
use serde_json::json;

use super::*;
use crate::testing::{FakeService, migrations, tool};
use crate::{Deps, Hooks, ServicesState, assemble, rules};

/// What the user allowed for the session was for the account they were asked with.
#[test]
fn an_answer_is_not_for_another_sign_in() {
    let fake = FakeService::start();
    fake.set_tools(vec![tool("write")]);
    let hooks = Hooks {
        services: Some(vec![fake.service()]),
        ..Hooks::default()
    };
    let mut core: PartCore<ServicesState, Hooks> = PartCore::start(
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
    let services = core.state().services.clone();
    let ask = BTreeMap::from([("write".to_string(), Setting::Ask)]);
    core.rt.block_on(services.set_tools("jira", ask)).unwrap();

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
        services.decide("local", "s1", "jira_write")
    };
    assert_eq!(allow(asked_with), Decision::Ask);
    let args = json!({});
    let call = services.call_as("local", "s1", "jira_write", args, None);
    assert_eq!(core.rt.block_on(call), Called::Ask);
    core.restart();
    let services = core.state().services.clone();
    let after = services.decide("local", "s1", "jira_write");
    assert_eq!(after, Decision::Ask);

    // With the sign-in there is, it is kept.
    let slot = services.slot("jira").unwrap();
    let number = slot.sign_in().unwrap().number;
    let kept = services.allow(&slot, number, allowed.clone());
    core.rt.block_on(kept).unwrap();
    let after = services.decide("local", "s1", "jira_write");
    assert_eq!(after, Decision::Go);
    assert!(fake.calls().is_empty());
}
