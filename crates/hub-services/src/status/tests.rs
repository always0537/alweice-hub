use serde_json::{Value, json};

use super::*;
use crate::Hooks;

#[test]
fn what_is_offered() {
    let offered: Vec<Value> = Hooks::default()
        .services()
        .into_iter()
        .map(|service| Slot::new(service, Known::default()).view())
        .map(|view| serde_json::to_value(view).unwrap())
        .collect();
    let ids: Vec<_> = offered.iter().map(|service| &service["id"]).collect();
    assert_eq!(ids, ["jira", "bitbucket", "slack", "github"]);
    assert_eq!(offered[0]["app"], Value::Null);
    let slack = &offered[2]["app"];
    assert!(slack["hint"].is_string() && slack["clientId"].is_null());
    assert_eq!(slack.get("hasSecret"), Some(&Value::Null));
    let github = json!({
        "id": "github",
        "name": "GitHub",
        "about": "Read and change repositories, issues and pull requests",
        "signInHint": null,
        "app": {
            "hint": "In your GitHub App's settings: add the address of this Hub followed by /services/callback as a Callback URL, copy the Client ID, and generate a client secret. Install the app on each account whose repositories the agents may use.",
            "clientId": null,
            "hasSecret": false,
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
    assert_eq!(offered[3], github);
}
