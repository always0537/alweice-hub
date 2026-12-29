//! What the user is told of the plugins that update themselves (PRD-67). The agents' plugins are in
//! memory and the marketplaces are Git repositories on this machine. That something is not told shows
//! in the next notice, which is of something else.

#![cfg(feature = "testing")]

mod common;

use common::hub::{HOUR, Hub, KINDS, MCP};
use common::live::wait_until;
use common::sign_in;
use serde_json::{Value, json};

/// The notice of these updates: the plugin, its version and the agents it was turned off in.
fn updated(plugins: &[(&str, &str, &[&str])]) -> Value {
    let plugin = |(name, version, off): &(&str, &str, &[&str])| json!({ "name": name, "version": version, "off": off });
    let plugins: Vec<Value> = plugins.iter().map(plugin).collect();
    json!({ "event": "updated", "plugins": plugins })
}

/// Every agent keeps copies, and has those of both plugins.
fn all_keep_copies(hub: &Hub) {
    hub.fake.keep_copies("claude");
    wait_until("the copies", || {
        let has = |name| hub.copy("claude", name) == Some((true, true));
        has("jira") && has("wiki")
    });
}

fn all_fail(hub: &Hub) {
    for kind in KINDS {
        hub.fake.fail(kind, "install_copy", "no");
    }
}

const ALL_LEFT: [&str; 6] = [
    "0 jira 1 - no",
    "1 jira 1 - no",
    "2 jira 1 - no",
    "0 wiki 1 - no",
    "1 wiki 1 - no",
    "2 wiki 1 - no",
];

#[test]
fn what_was_updated_is_told_in_one() {
    let mut hub = Hub::new();
    hub.commit("2", &[("wiki/.claude-plugin/plugin.json", "{}")]);
    hub.refresh();
    let mut expected = updated(&[("jira", "2.0.0", &[]), ("wiki", "", &[])]);
    expected["plugins"][1]["version"] = Value::Null;
    assert_eq!(hub.told(), expected);
    assert_eq!(hub.owed("jira"), None);
    hub.has_told_all();
}

#[test]
fn says_where_it_was_turned_off() {
    let mut hub = Hub::new();
    assert_eq!(hub.switch("wiki", 1, false), None);
    hub.fake.cannot_use("codex", "odd");
    hub.commit("2", &[("jira/.mcp.json", MCP), ("wiki/.mcp.json", MCP)]);
    hub.refresh();
    let expected = updated(&[("jira", "2.0.0", &["B"]), ("wiki", "2.0.0", &[])]);
    assert_eq!(hub.told(), expected);
    // It is off there already.
    hub.commit("3", &[]);
    hub.refresh();
    let expected = updated(&[("jira", "3.0.0", &[]), ("wiki", "3.0.0", &[])]);
    assert_eq!(hub.told(), expected);
}

#[test]
fn told_once_an_agent_has_it() {
    let mut hub = Hub::looking();
    all_keep_copies(&hub);
    let both = |version| updated(&[("jira", version, &[]), ("wiki", version, &[])]);
    hub.fake.fail("codex", "install_copy", "no");
    hub.commit("2", &[]);
    hub.refresh();
    assert_eq!(hub.told(), both("2.0.0"));
    hub.has_left(&["1 jira 1 - no", "1 wiki 1 - no"]);
    hub.fake.mend("codex", "install_copy");
    hub.later(HOUR);
    hub.has_left(&[]);

    all_fail(&hub);
    hub.commit("3", &[]);
    hub.refresh();
    hub.has_left(&ALL_LEFT);
    hub.fake.mend("claude", "install_copy");
    hub.later(HOUR);
    assert_eq!(hub.told(), both("3.0.0"));
    hub.fake.mend("codex", "install_copy");
    hub.fake.mend("agy", "install_copy");
    hub.later(HOUR);
    hub.has_left(&[]);

    // Where one that was not told yet turned it off is told with the next.
    all_fail(&hub);
    hub.fake.cannot_use("codex", "odd");
    hub.commit("4", &[("wiki/.mcp.json", MCP)]);
    hub.refresh();
    let mut left = ALL_LEFT;
    left[4] = "1 wiki 0 - no";
    hub.has_left(&left);
    hub.commit("5", &[]);
    hub.refresh();
    hub.has("wiki", "5");
    hub.has_left(&left);
    hub.fake.mend("claude", "install_copy");
    hub.later(HOUR);
    let expected = updated(&[("jira", "5.0.0", &[]), ("wiki", "5.0.0", &["B"])]);
    assert_eq!(hub.told(), expected);
    hub.has_told_all();
}

#[test]
fn the_users_own_update_is_not_told() {
    let mut hub = Hub::new();
    hub.set_plugin("jira", false);
    hub.commit("2", &[]);
    hub.refresh();
    assert_eq!(hub.told(), updated(&[("wiki", "2.0.0", &[])]));
    hub.owe("jira", &hub.content("jira"), &[]);
    assert_eq!(hub.update("jira"), None);
    assert_eq!(hub.in_store("jira"), "2");
    assert_eq!(hub.owed("jira"), None);
    // Nothing newer.
    hub.refresh();
    hub.commit("3", &[]);
    hub.refresh();
    assert_eq!(hub.told(), updated(&[("wiki", "3.0.0", &[])]));
    hub.has_told_all();
}

#[test]
fn an_update_a_stop_kept_from_being_told() {
    let mut hub = Hub::looking();
    hub.owe("jira", &hub.content("jira"), &[&hub.ids[1], "gone"]);
    hub.owe("wiki", "of one that did not get there", &[]);
    hub.c.restart();
    assert_eq!(hub.told(), updated(&[("jira", "1.0.0", &["B"])]));
    assert_eq!([hub.owed("jira"), hub.owed("wiki")], [None, None]);
    hub.c.restart();
    hub.cookie = sign_in(&hub.c);
    hub.commit("2", &[]);
    hub.refresh();
    let expected = updated(&[("jira", "2.0.0", &[]), ("wiki", "2.0.0", &[])]);
    assert_eq!(hub.told(), expected);
}

#[test]
fn turning_it_on_tells_what_was_updated() {
    let mut hub = Hub::new();
    hub.set_plugin("jira", false);
    hub.commit("2", &[]);
    hub.refresh();
    assert_eq!(hub.told(), updated(&[("wiki", "2.0.0", &[])]));
    hub.set_plugin("jira", true);
    assert_eq!(hub.told(), updated(&[("jira", "2.0.0", &[])]));
}

/// Only Windows keeps a folder with an open file in it from being moved.
#[cfg(windows)]
#[test]
fn one_that_was_not_replaced_is_not_told() {
    let mut hub = Hub::looking();
    all_keep_copies(&hub);
    let skill = common::plugins::store(&hub.c).join("plugins/jira/skills/a/SKILL.md");
    let in_use = |hub: &Hub| hub.row("jira")["autoError"]["code"] == "IN_USE";
    let open = std::fs::File::open(&skill).unwrap();
    hub.commit("2", &[]);
    hub.refresh();
    assert_eq!(hub.told(), updated(&[("wiki", "2.0.0", &[])]));
    wait_until("the reason", || in_use(&hub));
    assert_eq!(hub.owed("jira"), None);
    drop(open);

    // With one that no agent has yet.
    all_fail(&hub);
    hub.later(HOUR);
    hub.has("jira", "2");
    hub.has_left(&ALL_LEFT[..3]);
    let owed = hub.owed("jira");
    assert!(owed.is_some());
    let open = std::fs::File::open(&skill).unwrap();
    hub.commit("3", &[]);
    hub.refresh();
    hub.has("wiki", "3");
    wait_until("the reason", || in_use(&hub));
    assert_eq!(hub.owed("jira"), owed);
    drop(open);
}
