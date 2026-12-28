//! Installing, switching and removing plugins (PRD-53) on another machine. The other tests of
//! `/api/plugins/installed*` are in hub-plugins.

#![cfg(feature = "test-hooks")]

mod common;

use common::machines::{browser, connect_to};
use common::plugins::{
    FakePlugins, Repo, SKILL, add, core_with_agents, ended, jobs, names_in, started, states, store,
};
use common::{TestCore, next, try_connect};
use serde_json::{Value, json};

const JIRA: (&str, &str) = ("jira/skills/a/SKILL.md", SKILL);

/// A marketplace called `name` offering each of `plugins` from the folder of its name.
fn offering(name: &str, plugins: &[&str]) -> Value {
    let plugin = |name: &&str| json!({ "name": name, "source": format!("./{name}") });
    let plugins: Vec<Value> = plugins.iter().map(plugin).collect();
    json!({ "name": name, "plugins": plugins })
}

/// Every call so far that changes an agent.
fn changes(fake: &FakePlugins) -> Vec<String> {
    let mut calls = fake.calls();
    calls.retain(|call| !call.ends_with(" list"));
    calls
}

fn in_store(c: &TestCore) -> Vec<String> {
    names_in(&store(c).join("plugins"))
}

#[test]
fn on_another_machine() {
    let (a, cookie, on_a, _) = core_with_agents(&["claude"]);
    let (b, b_cookie, on_b, ids) = core_with_agents(&["claude", "codex"]);
    let repo = Repo::market(&b, "qa", &offering("qa", &["jira"]), &[JIRA]);
    add(&a, &cookie, &repo.url());
    let market = add(&b, &b_cookie, &repo.url());
    let bearer = a.bearer();
    let auth = [("Authorization", bearer.as_str())];
    let mut socket = try_connect(&a, "since=0&m=", &auth).unwrap();
    connect_to(&a, "m1", &b);
    while next(&mut socket)["type"] != "machine.resync" {}

    // Each through `a`: the job is `b`'s, and its end is heard at `a`.
    let mut run = |method: &str, path: &str, body: Option<Value>| {
        let body = body.map(|body| body.to_string());
        let there = format!("/api/machines/m1/api/plugins/installed{path}");
        let id = started(&browser(&a, &cookie, method, &there, body.as_deref()));
        assert_eq!(ended(&b, &b_cookie, &id), None);
        loop {
            let event = next(&mut socket);
            if event["type"] == "plugins.changed" {
                assert_eq!(event["machine"], "m1");
                if event["data"]["done"] == true {
                    break;
                }
            }
        }
        let there = "/api/machines/m1/api/plugins/hub";
        let listed = browser(&a, &cookie, "GET", there, None).json();
        assert_eq!(listed["jobs"], json!([]));
        states(&listed, "jira")
    };
    let jira = json!({ "marketplace": market, "plugin": "jira" });
    assert_eq!(run("POST", "", Some(jira)), ["on", "on"]);
    assert_eq!(in_store(&b), ["jira"]);
    let codex = format!("/jira/agents/{}", ids[1]);
    assert_eq!(
        run("PUT", &codex, Some(json!({ "on": false }))),
        ["on", "off"]
    );
    assert_eq!(run("DELETE", "/jira", None), ["unknown", "unknown"]);
    assert!(in_store(&b).is_empty());
    assert_eq!(
        changes(&on_b),
        [
            "claude turn_on jira reinstall",
            "codex turn_on jira reinstall",
            "codex turn_off jira",
            "claude remove jira",
            "codex remove jira"
        ]
    );

    assert!(on_a.calls().is_empty());
    assert!(in_store(&a).is_empty());
    assert!(jobs(&a, &cookie).is_empty());
}
