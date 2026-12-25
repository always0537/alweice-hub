//! The plugins of one project in one agent (PRD-54): keeping them, the folders some agents are
//! given, and starting agents with them. The agents' plugins are in memory
//! (`common::plugins`) and their sessions run on the script driver; no real CLI and no real
//! account is ever touched.

#![cfg(feature = "test-hooks")]

mod common;

use common::machines::browser;
use common::plugins::{
    FakePlugins, INSTALLED, Repo, SKILL, add, core_with_agents, ended, names_in, started, store,
};
use common::{Resp, TestCore};
use serde_json::{Value, json};

/// Adds a marketplace that offers each of `plugins`; its id.
fn add_market(c: &TestCore, cookie: &str, plugins: &[&str]) -> String {
    let offered: Vec<Value> = plugins
        .iter()
        .map(|name| json!({ "name": name, "source": format!("./{name}") }))
        .collect();
    let files: Vec<(String, &str)> = plugins
        .iter()
        .map(|name| (format!("{name}/skills/a/SKILL.md"), SKILL))
        .collect();
    let files: Vec<(&str, &str)> = files.iter().map(|(path, text)| (&**path, *text)).collect();
    let market = json!({ "name": "qa", "plugins": offered });
    add(c, cookie, &Repo::market(c, "qa", &market, &files).url())
}

fn install(c: &TestCore, cookie: &str, market: &str, plugin: &str) -> Resp {
    let body = json!({ "marketplace": market, "plugin": plugin }).to_string();
    browser(c, cookie, "POST", INSTALLED, Some(&body))
}

/// Installs `plugin`, which works.
fn install_ok(c: &TestCore, cookie: &str, market: &str, plugin: &str) {
    let id = started(&install(c, cookie, market, plugin));
    assert_eq!(ended(c, cookie, &id), None);
}

/// Removes `plugin`; how the job failed.
fn uninstall(c: &TestCore, cookie: &str, plugin: &str) -> Option<Value> {
    let r = browser(c, cookie, "DELETE", &format!("{INSTALLED}/{plugin}"), None);
    ended(c, cookie, &started(&r))
}

/// Writes a project's setting straight into the database.
fn put_row(c: &TestCore, agent: &str, project: &str, plugin: &str, on: bool) {
    c.db()
        .execute(
            "INSERT INTO project_plugins (agent_id, project_key, plugin, is_on)
             VALUES (?1, ?2, ?3, ?4)",
            (agent, project, plugin, on),
        )
        .unwrap();
}

/// Everything set, as `project plugin on`.
fn rows(c: &TestCore) -> Vec<String> {
    let db = c.db();
    let mut rows = db
        .prepare(
            "SELECT project_key || ' ' || plugin || ' ' || is_on FROM project_plugins ORDER BY 1",
        )
        .unwrap();
    let rows = rows.query_map([], |r| r.get(0)).unwrap();
    rows.map(Result::unwrap).collect()
}

/// A core with an agent of each of `kinds`, and `jira` and `jenkins` installed in them.
fn core_with_plugins(kinds: &[&str]) -> (TestCore, String, FakePlugins, Vec<String>, String) {
    let (c, cookie, fake, ids) = core_with_agents(kinds);
    let market = add_market(&c, &cookie, &["jira", "jenkins"]);
    install_ok(&c, &cookie, &market, "jira");
    install_ok(&c, &cookie, &market, "jenkins");
    (c, cookie, fake, ids, market)
}

#[test]
fn removing_a_plugin_forgets_its_settings() {
    let (c, cookie, fake, ids, _) = core_with_plugins(&["claude", "codex"]);
    put_row(&c, &ids[0], "one", "jira", true);
    put_row(&c, &ids[1], "two", "JIRA", false);
    put_row(&c, &ids[1], "two", "jenkins", false);
    let before = rows(&c);

    fake.fail("codex", "remove", "codex said no");
    assert!(uninstall(&c, &cookie, "jira").is_some());
    assert_eq!(rows(&c), before);

    fake.mend("codex", "remove");
    assert_eq!(uninstall(&c, &cookie, "jira"), None);
    assert_eq!(rows(&c), ["two jenkins 0"]);
}

#[test]
fn installing_starts_without_settings() {
    let (c, cookie, _, ids) = core_with_agents(&["claude"]);
    let market = add_market(&c, &cookie, &["jira", "jenkins"]);
    put_row(&c, &ids[0], "one", "Jira", false);
    put_row(&c, &ids[0], "two", "jira", true);
    put_row(&c, &ids[0], "two", "jenkins", true);
    install_ok(&c, &cookie, &market, "jira");
    assert_eq!(rows(&c), ["two jenkins 1"]);

    // They cannot be forgotten: nothing is installed.
    c.db()
        .execute("ALTER TABLE project_plugins RENAME TO away", [])
        .unwrap();
    let id = started(&install(&c, &cookie, &market, "jenkins"));
    let failed = ended(&c, &cookie, &id).unwrap();
    assert_eq!(failed["error"]["code"], "INTERNAL");
    assert_eq!(names_in(&store(&c).join("plugins")), ["jira"]);
}
