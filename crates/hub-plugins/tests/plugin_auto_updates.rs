//! Plugins that are updated without being asked (PRD-67). Marketplaces are Git repositories on this
//! machine and the agents' plugins are in memory (`common::plugins`); no real CLI and no real
//! account is ever touched.

#![cfg(feature = "testing")]

mod common;

use std::fs;
use std::time::Duration;

use common::hub::{HOUR, Hub, MCP};
use common::live::wait_until;
use common::machines::eventually;
use common::plugins::{INSTALLED, SKILL, own};
use common::sign_in;
use serde_json::Value;

#[test]
fn a_newer_one_is_taken_by_itself() {
    let mut hub = Hub::looking();
    hub.commit("2", &[]);
    let held = hub.fake.hold("codex", "install_copy");
    hub.refresh();
    wait_until("codex to be asked", || {
        hub.fake.has_waited("codex", "install_copy")
    });
    assert_eq!(hub.jobs(), ["update jira", "update wiki"]);
    held.add_permits(99);
    let is_new = |hub: &Hub, version: &str| {
        for name in ["jira", "wiki"] {
            hub.has(name, version);
            assert_eq!(hub.copy("codex", name), Some((true, true)));
            assert_eq!(hub.copy("agy", name), Some((true, true)));
            assert_eq!(hub.states(name), ["on", "on", "on"]);
            let row = hub.row(name);
            assert_eq!(row["update"], Value::Null);
            assert_eq!(row["version"], format!("{version}.0.0"));
        }
        assert!(hub.jobs().is_empty());
    };
    is_new(&hub, "2");

    // The check of every hour.
    hub.commit("3", &[]);
    hub.later(HOUR);
    is_new(&hub, "3");

    hub.set_marketplace(false);
    hub.commit("4", &[]);
    hub.refresh();
    is_new(&hub, "4");
}

#[test]
fn one_that_is_off_waits_for_its_user() {
    let hub = Hub::new();
    hub.set_plugin("jira", false);
    hub.commit("2", &[]);
    hub.refresh();
    hub.has("wiki", "2");
    assert_eq!(hub.in_store("jira"), "1");
    assert_eq!(hub.row("jira")["update"]["version"], "2.0.0");
    assert_eq!(hub.update("jira"), None);
    assert_eq!(hub.in_store("jira"), "2");
}

#[test]
fn turning_it_on_updates_at_once() {
    let hub = Hub::new();
    hub.set_plugin("jira", false);
    hub.commit("2", &[]);
    hub.refresh();
    hub.has("wiki", "2");
    assert_eq!(hub.in_store("jira"), "1");
    // No time goes by, and nothing else is looked at.
    hub.set_plugin("jira", true);
    hub.has("jira", "2");
}

#[test]
fn what_was_off_stays_off() {
    let hub = Hub::new();
    assert_eq!(hub.switch("jira", 0, false), None);
    assert_eq!(hub.switch("jira", 1, false), None);
    let set = "INSERT INTO project_switches (kind, project_key, plugin, is_on)
               VALUES (?1, 'p', 'jira', ?2)";
    for (kind, on) in [("claude", true), ("codex", true), ("agy", false)] {
        hub.c.db().execute(set, (kind, on)).unwrap();
    }
    let rows = |hub: &Hub| -> String {
        let sql = "SELECT group_concat(kind || project_key || plugin || is_on, ' ')
                   FROM (SELECT * FROM project_switches ORDER BY kind)";
        hub.c.db().query_row(sql, [], |r| r.get(0)).unwrap()
    };
    let before = rows(&hub);
    hub.commit("2", &[("wiki/.mcp.json", MCP)]);
    hub.fake.cannot_use("codex", "odd");
    hub.refresh();
    hub.has("jira", "2");
    hub.has("wiki", "2");
    assert_eq!(hub.states("jira"), ["off", "off", "on"]);
    assert_eq!(hub.copy("codex", "jira"), Some((true, false)));
    assert_eq!(rows(&hub), before);

    assert_eq!(hub.states("wiki"), ["on", "cant_use", "on"]);
    assert_eq!(hub.copy("codex", "wiki"), Some((true, false)));
    assert_eq!(hub.copy("agy", "wiki"), Some((true, true)));
}

#[test]
fn more_servers_are_fine_and_hooks_are_not() {
    let hub = Hub::new();
    let calls = hub.fake.calls().len();
    let more = [("wiki/.mcp.json", MCP), ("jira/hooks/hooks.json", "{}")];
    hub.commit("2", &more);
    hub.refresh();
    hub.has("wiki", "2");
    assert_eq!(hub.row("wiki")["mcpServers"], 1);
    assert_eq!(hub.in_store("jira"), "1");
    assert_eq!(hub.row("jira")["update"]["blocked"], "extras");
    assert!(hub.jobs().is_empty());
    let calls = hub.fake.calls().split_off(calls);
    assert!(!calls.iter().any(|call| call.contains("jira")), "{calls:?}");
}

#[test]
fn one_that_is_going_is_left_alone() {
    let hub = Hub::new();
    hub.fake.fail("codex", "remove", "codex said no");
    let path = format!("{INSTALLED}/jira");
    assert!(hub.run("DELETE", &path, None).is_some());
    let left = "INSERT INTO plugin_pending (agent_id, plugin, is_on, own, had_ours, error)
                VALUES (?1, 'jira', 1, NULL, 1, 'no')";
    hub.c.db().execute(left, [&hub.ids[1]]).unwrap();
    let calls = hub.fake.calls().len();
    hub.commit("2", &[]);
    hub.refresh();
    hub.has("wiki", "2");
    assert_eq!(hub.in_store("jira"), "1");
    assert_eq!(hub.jobs(), ["remove jira"]);
    let calls = hub.fake.calls().split_off(calls);
    assert!(!calls.iter().any(|call| call.contains("jira")), "{calls:?}");
}

#[test]
fn nothing_goes_on_by_itself_when_off() {
    let mut hub = Hub::with(|hooks| {
        hooks.auto_updates = Some(false);
        hooks.sync = Some(Duration::from_millis(200));
    });
    hub.commit("2", &[]);
    hub.refresh();
    hub.later(HOUR);
    hub.let_it_look();
    for name in ["jira", "wiki"] {
        assert_eq!(hub.in_store(name), "1");
        assert_eq!(hub.row(name)["update"]["version"], "2.0.0");
    }
    // A job that was asked for before would be done by now.
    assert_eq!(hub.update("wiki"), None);
    assert_eq!([hub.in_store("jira"), hub.in_store("wiki")], ["1", "2"]);
}

/// In an hour and not before, the Hub does what is left in Codex, where `method` fails until then.
fn is_tried_in_an_hour(hub: &mut Hub, method: &str) {
    let calls = |hub: &Hub| {
        let start = format!("codex {method} ");
        let calls = hub.fake.calls().into_iter();
        calls.filter(|call| call.starts_with(&start)).count()
    };
    let before = calls(hub);
    hub.later(HOUR - 1);
    hub.let_it_look();
    assert_eq!(calls(hub), before);
    hub.fake.mend("codex", method);
    hub.later(1);
    hub.has_left(&[]);
}

#[test]
fn an_agent_that_failed_is_tried_again() {
    let mut hub = Hub::looking();
    hub.commit("2", &[]);
    hub.fake.fail("codex", "install_copy", "no");
    hub.refresh();
    hub.has_left(&["1 jira 1 - no", "1 wiki 1 - no"]);
    for name in ["jira", "wiki"] {
        assert_eq!(hub.in_store(name), "2");
        assert_eq!(hub.copy("codex", name), Some((false, true)));
        assert_eq!(hub.copy("agy", name), Some((true, true)));
        assert_eq!(hub.row(name)["agents"][1]["pending"]["error"], "no");
    }
    is_tried_in_an_hour(&mut hub, "install_copy");
    for name in ["jira", "wiki"] {
        assert_eq!(hub.copy("codex", name), Some((true, true)));
        assert_eq!(hub.row(name)["agents"][1]["pending"], Value::Null);
    }

    // Nothing newer: what could not be put back, and then not be turned off either. The plugin
    // that does not update itself waits for its user.
    hub.set_plugin("wiki", false);
    hub.fake.fail("codex", "install_copy", "no");
    for name in ["jira", "wiki"] {
        hub.fake.take("codex", name);
    }
    hub.has_left(&["1 jira 1 - no", "1 wiki 1 - no"]);
    assert!(hub.switch("jira", 1, false).is_some());
    assert_eq!(hub.left(), ["1 jira 0 - no", "1 wiki 1 - no"]);
    hub.later(HOUR - 1);
    let before = hub.count("codex install_copy jira");
    hub.let_it_look();
    assert_eq!(hub.count("codex install_copy jira"), before);
    hub.fake.mend("codex", "install_copy");
    hub.later(1);
    hub.has_left(&["1 wiki 1 - no"]);
    assert_eq!(hub.copy("codex", "jira"), Some((true, false)));
    assert_eq!(hub.copy("codex", "wiki"), None);
}

#[test]
fn a_move_waits_for_its_user() {
    let mut hub = Hub::looking();
    let row = "INSERT INTO plugin_pending (agent_id, plugin, is_on, own, had_ours, error)
               VALUES (?1, ?2, 1, 'qa', 1, 'busy')";
    for name in ["jira", "wiki"] {
        hub.fake.put("codex", own(name, Some("qa"), "0.5.0", true));
        hub.c.db().execute(row, [&hub.ids[1], name]).unwrap();
    }
    // Of `wiki` there is no newer one that is taken.
    hub.commit("2", &[("wiki/hooks/hooks.json", "{}")]);
    hub.refresh();
    hub.has("jira", "2");
    let moves = ["1 jira 1 qa busy", "1 wiki 1 qa busy"];
    hub.has_left(&moves);
    assert_eq!(hub.copy("agy", "jira"), Some((true, true)));
    assert_eq!(hub.copy("codex", "jira"), Some((false, true)));
    // What this look has for `wiki` comes after the update.
    hub.commit("3", &[]);
    hub.later(HOUR);
    hub.has("jira", "3");
    hub.has_left(&moves);
    let has_own = |hub: &Hub, name: &str| {
        let plugins = hub.fake.plugins("codex");
        plugins.iter().any(|p| p.name == name && !p.ours)
    };
    assert!(has_own(&hub, "jira") && has_own(&hub, "wiki"));

    assert_eq!(hub.settle("jira", 1), None);
    assert_eq!(hub.left(), moves[1..]);
    assert!(!has_own(&hub, "jira"));
    assert_eq!(hub.copy("codex", "jira"), Some((true, true)));
}

#[test]
fn an_agent_that_cannot_be_read_is_tried_again() {
    let mut hub = Hub::looking();
    hub.fake.fail("claude", "list", "no");
    hub.fake.fail("codex", "list", "no");
    hub.let_it_look();
    let forget = "DELETE FROM plugin_settings WHERE plugin = 'wiki'";
    assert_eq!(hub.c.db().execute(forget, []).unwrap(), 3);
    hub.commit("2", &[]);
    hub.refresh();
    hub.has("wiki", "2");
    // The one that keeps no copy has the new one all the same.
    hub.has_left(&["1 jira 1 - no"]);
    assert_eq!(hub.in_store("jira"), "2");
    assert_eq!(hub.copy("codex", "jira"), Some((false, true)));
    is_tried_in_an_hour(&mut hub, "list");
    assert_eq!(hub.copy("codex", "jira"), Some((true, true)));
}

#[test]
fn tries_again_with_every_marketplace_off() {
    let mut hub = Hub::looking();
    hub.set_marketplace(false);
    hub.commit("2", &[]);
    hub.fake.fail("codex", "install_copy", "no");
    hub.refresh();
    hub.has_left(&["1 jira 1 - no", "1 wiki 1 - no"]);
    is_tried_in_an_hour(&mut hub, "install_copy");
    assert_eq!(hub.copy("codex", "jira"), Some((true, true)));
}

/// Only Windows keeps a folder with an open file in it from being moved.
#[cfg(windows)]
#[test]
fn one_in_use_is_tried_again() {
    use common::hub::KINDS;
    use common::plugins::store;
    use serde_json::json;

    let mut hub = Hub::looking();
    let open = fs::File::open(store(&hub.c).join("plugins/jira/skills/a/SKILL.md")).unwrap();
    hub.commit("2", &[]);
    let before = KINDS.map(|kind| hub.copy(kind, "jira"));
    hub.refresh();
    hub.has("wiki", "2");
    let error = json!({
        "code": "IN_USE",
        "message": "Some of its files are in use. End the conversations that use it, \
                    then try again.",
    });
    wait_until("the reason", || hub.row("jira")["autoError"] == error);
    assert_eq!(hub.row("wiki")["autoError"], Value::Null);
    assert_eq!(hub.in_store("jira"), "1");
    assert_eq!(KINDS.map(|kind| hub.copy(kind, "jira")), before);
    assert_eq!(hub.left(), [""; 0]);

    drop(open);
    hub.later(HOUR);
    hub.has("jira", "2");
    assert_eq!(hub.row("jira")["autoError"], Value::Null);
}

#[test]
fn says_why_it_was_not_replaced() {
    let mut hub = Hub::new();
    let skill = |version: &str| format!("{SKILL}{version}");
    let (_, far) = hub.add_far();
    let away = far.dir.with_extension("away");
    let error = |hub: &Hub| hub.row("far")["autoError"].clone();

    // Turned on when a newer one is known and cannot be downloaded any more.
    let fail = |hub: &Hub, version: &str| {
        hub.set_plugin("far", false);
        assert_eq!(error(hub), Value::Null);
        far.commit(&[("skills/a/SKILL.md", &skill(version))]);
        hub.refresh();
        eventually(Duration::from_secs(30), "the check", || {
            hub.is_quiet() && !hub.row("far")["update"].is_null()
        });
        fs::rename(&far.dir, &away).unwrap();
        hub.set_plugin("far", true);
        wait_until("the reason", || !error(hub).is_null());
        assert_eq!(error(hub)["code"], "DOWNLOAD_FAILED");
        assert!(error(hub)["message"].is_string());
        fs::rename(&away, &far.dir).unwrap();
    };
    fail(&hub, "2");
    hub.c.restart();
    hub.cookie = sign_in(&hub.c);
    assert_eq!(error(&hub)["code"], "DOWNLOAD_FAILED");
    assert_eq!(hub.in_store("far"), "1");

    assert_eq!(hub.update("far"), None);
    assert_eq!(hub.in_store("far"), "2");
    assert_eq!(error(&hub), Value::Null);

    fail(&hub, "3");
    hub.set_plugin("far", false);
    assert_eq!(error(&hub), Value::Null);

    fail(&hub, "4");
    assert_eq!(hub.run("DELETE", &format!("{INSTALLED}/far"), None), None);
    assert_eq!(hub.row("far")["installed"], false);
    assert_eq!(error(&hub), Value::Null);
}

#[test]
fn an_agent_is_tried_again_while_the_newer_one_fails() {
    let mut hub = Hub::new();
    let (_, far) = hub.add_far();
    let commit = |version: &str| {
        far.commit(&[("skills/a/SKILL.md", &format!("{SKILL}{version}"))]);
    };
    // Those of filling and of going on are called the same.
    let settled = |hub: &Hub| {
        let log = fs::read_to_string(hub.c.data_dir().join("logs/core.log")).unwrap();
        log.matches(" settle done").count()
    };
    hub.fake.fail("codex", "install_copy", "no");
    commit("2");
    hub.refresh();
    hub.has("far", "2");
    hub.has_left(&["1 far 1 - no"]);

    // The newer one gets there, and to the agent with it.
    hub.fake.mend("codex", "install_copy");
    let before = settled(&hub);
    commit("3");
    hub.refresh();
    hub.has("far", "3");
    hub.has_left(&[]);
    assert_eq!(hub.copy("codex", "far"), Some((true, true)));
    assert_eq!(settled(&hub), before);

    // It does not: the agent gets what the store has.
    hub.fake.fail("codex", "install_copy", "no");
    commit("4");
    hub.refresh();
    hub.has("far", "4");
    hub.has_left(&["1 far 1 - no"]);
    hub.fake
        .put("claude", own("far", Some("more"), "0.5.0", true));
    let to_move = "INSERT INTO plugin_pending (agent_id, plugin, is_on, own, had_ours, error)
                   VALUES (?1, 'far', 1, 'more', 1, 'busy')";
    hub.c.db().execute(to_move, [&hub.ids[0]]).unwrap();
    hub.set_plugin("far", false);
    commit("5");
    hub.refresh();
    eventually(Duration::from_secs(30), "the check", || {
        hub.is_quiet() && !hub.row("far")["update"].is_null()
    });
    fs::rename(&far.dir, far.dir.with_extension("away")).unwrap();
    hub.fake.mend("codex", "install_copy");
    hub.set_plugin("far", true);
    hub.has_left(&["0 far 1 more busy"]);
    wait_until("the reason", || !hub.row("far")["autoError"].is_null());
    assert_eq!(hub.row("far")["autoError"]["code"], "DOWNLOAD_FAILED");
    assert_eq!(hub.in_store("far"), "4");
    assert_eq!(hub.copy("codex", "far"), Some((true, true)));
    assert_eq!(settled(&hub), before + 1);
}
