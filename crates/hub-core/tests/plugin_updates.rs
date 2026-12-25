//! Updating installed plugins in every agent (PRD-55). Marketplaces are Git repositories on this
//! machine and the agents' plugins are in memory (`common::plugins`); no real CLI and no real
//! account is ever touched.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;

use common::machines::browser;
use common::plugins::{
    INSTALLED, Repo, SKILL, add, core, core_with_agents, ended, install as put_in_store, list,
    names_in, row, started, store, write,
};
use common::{TestCore, sign_in};
use serde_json::{Value, json};

/// A marketplace called `qa` offering each of `plugins` from the folder of its name.
fn offering(plugins: &[&str]) -> Value {
    let plugin = |name: &&str| json!({ "name": name, "source": format!("./{name}") });
    let plugins: Vec<Value> = plugins.iter().map(plugin).collect();
    json!({ "name": "qa", "plugins": plugins })
}

/// Installs the plugin, which works.
fn install(c: &TestCore, cookie: &str, marketplace: &str, plugin: &str) {
    let body = json!({ "marketplace": marketplace, "plugin": plugin }).to_string();
    let id = started(&browser(c, cookie, "POST", INSTALLED, Some(&body)));
    assert_eq!(ended(c, cookie, &id), None, "{plugin}");
}

/// Removes the plugin; how that failed.
fn uninstall(c: &TestCore, cookie: &str, plugin: &str) -> Option<Value> {
    let r = browser(c, cookie, "DELETE", &format!("{INSTALLED}/{plugin}"), None);
    ended(c, cookie, &started(&r))
}

/// Notes that the plugin is still to be turned on or off in the agent.
fn put_pending(c: &TestCore, agent: &str, plugin: &str, on: bool) {
    c.db()
        .execute(
            "INSERT INTO plugin_pending (agent_id, plugin, is_on, own, had_ours, error)
             VALUES (?1, ?2, ?3, NULL, 1, NULL)",
            (agent, plugin, on),
        )
        .unwrap();
}

/// What is still to be done, as `agent plugin is_on`.
fn pending(c: &TestCore) -> Vec<String> {
    let db = c.db();
    let mut rows = db
        .prepare("SELECT agent_id || ' ' || plugin || ' ' || is_on FROM plugin_pending ORDER BY 1")
        .unwrap();
    let rows = rows.query_map([], |r| r.get(0)).unwrap();
    rows.map(Result::unwrap).collect()
}

#[test]
fn a_restart_puts_the_store_right() {
    let (mut c, _) = core();
    for name in ["jira", "anc"] {
        put_in_store(&c, "01GONE", name, &[("skills/a/SKILL.md", SKILL)]);
    }
    let store = store(&c);
    fs::rename(store.join("plugins/jira"), store.join(".old-jira")).unwrap();
    write(&store, ".old-anc/skills/a/SKILL.md", "old");
    c.restart();
    let cookie = sign_in(&c);
    let listed = list(&c, &cookie);
    for name in ["jira", "anc"] {
        assert_eq!(row(&listed, name)["installed"], true, "{name}");
        let text = fs::read_to_string(store.join("plugins").join(name).join("skills/a/SKILL.md"));
        assert_eq!(text.unwrap(), SKILL, "{name}");
    }
    assert_eq!(names_in(&store), [".claude-plugin", "plugins"]);
}

#[test]
fn removing_a_plugin_forgets_what_was_left() {
    let (c, cookie, fake, ids) = core_with_agents(&["claude", "codex"]);
    let files = [
        ("jira/skills/a/SKILL.md", SKILL),
        ("anc/skills/a/SKILL.md", SKILL),
    ];
    let repo = Repo::market(&c, "qa", &offering(&["jira", "anc"]), &files);
    let market = add(&c, &cookie, &repo.url());
    put_pending(&c, &ids[0], "Jira", false);
    put_pending(&c, &ids[0], "anc", false);
    let other = format!("{} anc 0", ids[0]);
    install(&c, &cookie, &market, "jira");
    assert_eq!(pending(&c), [other.as_str()]);

    put_pending(&c, &ids[0], "jira", true);
    put_pending(&c, &ids[1], "JIRA", false);
    let before = pending(&c);
    fake.fail("codex", "remove", "codex said no");
    assert!(uninstall(&c, &cookie, "jira").is_some());
    assert_eq!(pending(&c), before);
    fake.mend("codex", "remove");
    assert_eq!(uninstall(&c, &cookie, "jira"), None);
    assert_eq!(pending(&c), [other.as_str()]);
}
