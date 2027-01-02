use serde_json::{Value, json};

use super::*;
use crate::Hooks;
use crate::accounts::Account;
use crate::testing::one_service::OneService;

fn used_first() -> Known {
    let account = Account {
        id: "4f0c".to_string(),
        name: "main".to_string(),
        starts_on: true,
        ..Account::default()
    };
    Known {
        account,
        ..Known::default()
    }
}

#[test]
fn what_is_offered() {
    let offered: Vec<Value> = Hooks::default()
        .services()
        .into_iter()
        .map(|service| ServiceView::of(&[Arc::new(Slot::new(service, used_first()))]))
        .map(|view| serde_json::to_value(view).unwrap())
        .collect();
    let ids: Vec<_> = offered.iter().map(|service| &service["id"]).collect();
    assert_eq!(ids, ["jira", "bitbucket", "slack", "github"]);
    assert_eq!(offered[0]["accounts"][0]["app"], Value::Null);
    let slack = &offered[2]["accounts"][0]["app"];
    assert!(slack["hint"].is_string() && slack["clientId"].is_null());
    assert_eq!(slack.get("hasSecret"), Some(&Value::Null));
    let github = json!({
        "id": "github",
        "name": "GitHub",
        "about": "Read and change repositories, issues and pull requests",
        "signInHint": null,
        "canAdd": false,
        "accounts": [{
        "id": "4f0c",
        "name": "main",
        "about": "",
        "startsOn": true,
        "app": {
            "hint": "In your GitHub App's settings: add the address of this Hub followed by /services/callback as a Callback URL, copy the Client ID, and generate a client secret. Install the app on each account whose repositories the agents may use.",
            "clientId": null,
            "hasSecret": false,
        },
        "state": "off",
        "problem": null,
        "signedInAs": null,
        "sites": [],
        "listedAt": null,
        "listProblem": null,
        "tools": [],
        "switches": {},
        }],
    });
    assert_eq!(offered[3], github);
}

#[test]
fn another_account_can_be_added_once_one_was_signed_in() {
    let mut one = OneService::jira();
    let view = |one: &OneService| serde_json::to_value(one.services().views()).unwrap();
    let second = one.add_account("jira", "second").id.clone();
    assert_eq!(view(&one)[0]["canAdd"], false);
    let slot = one.services().slot(&second).unwrap();
    one.sign_in_slot(&slot, &one.fake);

    let now = view(&one);
    assert_eq!(now.as_array().unwrap().len(), 1);
    assert_eq!(now[0]["canAdd"], true);
    let accounts = now[0]["accounts"].as_array().unwrap();
    let shown = accounts.iter().map(|account| {
        let keys = ["name", "startsOn", "state", "signedInAs", "sites"];
        keys.map(|key| account[key].clone())
    });
    let expected = [
        json!(["main", true, "off", null, []]),
        json!([
            "second",
            false,
            "connected",
            "Mei Lin",
            ["example.atlassian.net"]
        ]),
    ];
    assert_eq!(json!(shown.collect::<Vec<_>>()), json!(expected));

    one.core
        .rt
        .block_on(one.services().sign_out(&slot))
        .unwrap();
    for _ in 0..2 {
        assert_eq!(view(&one)[0]["canAdd"], true);
        one.core.restart();
    }
}
