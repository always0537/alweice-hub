#![cfg(feature = "testing")]

mod common;

use std::fs;
use std::path::PathBuf;

use common::hub::{HOUR, Hub, KINDS, MCP};
use common::live::wait_until;
use common::plugins::{INSTALLED, JOBS, Repo, ended, started};
use common::sign_in;
use serde_json::{Value, json};

fn updated(plugins: &[(&str, &str, &[&str])]) -> Value {
    let plugin = |(name, version, off): &(&str, &str, &[&str])| json!({ "name": name, "version": version, "off": off });
    let plugins: Vec<Value> = plugins.iter().map(plugin).collect();
    json!({ "event": "updated", "plugins": plugins })
}

fn failed(problems: &[Value]) -> Value {
    json!({ "event": "failed", "problems": problems })
}

fn cant_install(name: &str, blocked: &str, extras: &[&str]) -> Value {
    let why = json!({
        "code": "CANT_INSTALL",
        "message": "This plugin can't be installed.",
        "blocked": blocked,
        "extras": extras,
    });
    json!({ "kind": "update", "name": name, "why": why })
}

fn codex_failed(name: &str, message: &str) -> Value {
    let why = json!({
        "code": "AGENTS_FAILED",
        "message": "Couldn't change B",
        "failures": [{ "agent": "B", "message": message }],
    });
    json!({ "kind": "update", "name": name, "why": why })
}

fn assert_not_checked(told: &Value, before: &[Value], name: &str) {
    let problems = told["problems"].as_array().unwrap();
    let (last, rest) = problems.split_last().unwrap();
    assert_eq!((&told["event"], rest), (&json!("failed"), before));
    assert_eq!(
        (&last["kind"], &last["name"]),
        (&json!("check"), &json!(name))
    );
    assert_eq!(last["why"]["code"], "DOWNLOAD_FAILED");
    assert!(last["why"]["message"].is_string());
    assert_eq!(last["why"].as_object().unwrap().len(), 2);
}

struct Away {
    dir: PathBuf,
    away: PathBuf,
}

impl Away {
    fn new(repo: &Repo) -> Away {
        let away = Away {
            dir: repo.dir.clone(),
            away: repo.dir.with_extension("away"),
        };
        fs::rename(&away.dir, &away.away).unwrap();
        away
    }
}

fn only_wiki_is_told(hub: &mut Hub, secs: i64) {
    let version = hub.row("wiki")["version"].clone();
    hub.owe("wiki", &hub.content("wiki"), &[]);
    hub.later(secs);
    let expected = updated(&[("wiki", version.as_str().unwrap(), &[])]);
    assert_eq!(hub.told(), expected);
}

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
    let open = fs::File::open(&skill).unwrap();
    hub.commit("2", &[]);
    hub.refresh();
    assert_eq!(hub.told(), updated(&[("wiki", "2.0.0", &[])]));
    wait_until("the reason", || in_use(&hub));
    assert_eq!(hub.owed("jira"), None);
    drop(open);

    all_fail(&hub);
    hub.later(HOUR);
    hub.has("jira", "2");
    hub.has_left(&ALL_LEFT[..3]);
    let owed = hub.owed("jira");
    assert!(owed.is_some());
    let open = fs::File::open(&skill).unwrap();
    hub.commit("3", &[]);
    hub.refresh();
    hub.has("wiki", "3");
    wait_until("the reason", || in_use(&hub));
    assert_eq!(hub.owed("jira"), owed);
    drop(open);
}

#[test]
fn at_most_two() {
    let mut hub = Hub::looking();
    let (more, _) = hub.add_far();
    let _away = Away::new(&more);
    hub.later(HOUR);
    wait_until("the failure", || hub.marketplace_fails().is_some());
    hub.commit("2", &[("jira/hooks/hooks.json", "{}")]);
    hub.later(24 * HOUR);
    assert_eq!(hub.told(), updated(&[("wiki", "2.0.0", &[])]));
    let jira = cant_install("jira", "extras", &["hooks"]);
    assert_not_checked(&hub.told(), &[jira], "more");
    only_wiki_is_told(&mut hub, HOUR);
    hub.has_told_all();
}

#[test]
fn a_restart_does_not_tell_it_again() {
    let mut hub = Hub::looking();
    hub.fake.fail("codex", "install_copy", "no");
    hub.commit("2", &[("jira/hooks/hooks.json", "{}")]);
    hub.refresh();
    assert_eq!(hub.told(), updated(&[("wiki", "2.0.0", &[])]));
    let hooks = failed(&[cant_install("jira", "extras", &["hooks"])]);
    assert_eq!(hub.told(), hooks);
    let _away = Away::new(&hub.repo);
    hub.later(HOUR);
    wait_until("the failure", || hub.marketplace_fails().is_some());
    hub.later(24 * HOUR);
    assert_not_checked(&hub.told(), &[codex_failed("wiki", "no")], "qa");
    for _ in 0..2 {
        hub.owe("wiki", &hub.content("wiki"), &[]);
        hub.c.restart();
        hub.cookie = sign_in(&hub.c);
        assert_eq!(hub.told(), updated(&[("wiki", "2.0.0", &[])]));
        only_wiki_is_told(&mut hub, HOUR);
    }
    hub.has_told_all();
}

#[test]
fn one_that_is_off_or_gone_does_not_count() {
    let mut hub = Hub::looking();
    all_keep_copies(&hub);
    for name in ["jira", "wiki"] {
        assert_eq!(hub.switch(name, 2, false), None);
    }
    for file in fs::read_dir(hub.c.bin()).unwrap() {
        let path = file.unwrap().path();
        if path.file_stem().is_some_and(|name| name == "codex") {
            fs::remove_file(path).unwrap();
        }
    }
    assert_eq!(hub.states("jira"), ["on", "unavailable", "off"]);
    hub.fake.fail("claude", "install_copy", "no");
    hub.commit("2", &[]);
    hub.refresh();
    let left = ["0 jira 1 - no", "0 wiki 1 - no"];
    hub.has_left(&left);
    let tries = hub.count("claude install_copy wiki");
    hub.later(HOUR);
    wait_until("the next try", || {
        hub.count("claude install_copy wiki") > tries
    });
    hub.has_told_all();
    assert!(hub.owed("jira").is_some() && hub.owed("wiki").is_some());
    hub.has_left(&left);
    hub.fake.mend("claude", "install_copy");
    hub.later(HOUR);
    let expected = updated(&[("jira", "2.0.0", &[]), ("wiki", "2.0.0", &[])]);
    assert_eq!(hub.told(), expected);
    hub.has_told_all();
}

#[test]
fn trying_it_oneself_does_not_start_over() {
    let mut hub = Hub::looking();
    hub.fake.fail("codex", "install_copy", "no");
    hub.commit("2", &[]);
    hub.refresh();
    let expected = updated(&[("jira", "2.0.0", &[]), ("wiki", "2.0.0", &[])]);
    assert_eq!(hub.told(), expected);
    hub.has_left(&["1 jira 1 - no", "1 wiki 1 - no"]);
    let since = hub.plugin_fails("wiki");
    hub.later(24 * HOUR);
    let both = [codex_failed("jira", "no"), codex_failed("wiki", "no")];
    assert_eq!(hub.told(), failed(&both));

    let held = hub.fake.hold("codex", "install_copy");
    hub.later(HOUR);
    let waiting = |hub: &Hub| {
        let jobs = hub.send("GET", JOBS, None).json();
        let mut jobs = jobs["jobs"].as_array().unwrap().clone();
        jobs.retain(|job| job["plugin"] == "wiki" && job["state"] == "waiting");
        jobs.first().map(|job| job["id"].clone())
    };
    wait_until("the Hub's own job", || waiting(&hub).is_some());
    let path = format!("{INSTALLED}/wiki/agents/{}/settle", hub.ids[1]);
    let job = started(&hub.send("POST", &path, Some(json!({}))));
    assert_eq!(waiting(&hub), Some(json!(job)));
    held.add_permits(999);
    assert!(ended(&hub.c, &hub.cookie, &job).is_some());
    for secs in [HOUR, 24 * HOUR, HOUR] {
        only_wiki_is_told(&mut hub, secs);
    }
    assert_eq!(hub.plugin_fails("wiki"), since);
    hub.has_told_all();
}
