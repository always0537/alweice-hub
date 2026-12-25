//! The plugins of one project in one agent (PRD-54): keeping them, the folders some agents are
//! given, and starting agents with them. The agents' plugins are in memory
//! (`common::plugins`) and their sessions run on the script driver; no real CLI and no real
//! account is ever touched.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::machines::browser;
use common::plugins::{
    FakePlugins, INSTALLED, Repo, SKILL, add, core_with_agents, ended, names_in, plugins_dir,
    started, store,
};
use common::{Resp, TestCore, files_under};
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

/// `<data folder>/plugins/projects/<rel>`.
fn folder(c: &TestCore, rel: &str) -> PathBuf {
    plugins_dir(c, "projects").join(rel)
}

/// Where the plugin `name` is in the folder that turns it on.
fn plugin_on(c: &TestCore, name: &str) -> PathBuf {
    folder(c, "on")
        .join(name)
        .join(".agents/plugins")
        .join(name)
}

fn off_file(c: &TestCore, name: &str) -> PathBuf {
    folder(c, "off").join(name).join(".agents/plugins.json")
}

/// Every file under `dir` but those of `except`, by its path, with its content.
fn contents(dir: &Path, except: &[&str]) -> Vec<(PathBuf, Vec<u8>)> {
    let mut files: Vec<(PathBuf, Vec<u8>)> = files_under(dir)
        .into_iter()
        .map(|file| {
            (
                file.strip_prefix(dir).unwrap().to_path_buf(),
                fs::read(&file).unwrap(),
            )
        })
        .filter(|(rel, _)| !except.contains(&rel.to_str().unwrap()))
        .collect();
    files.sort();
    files
}

/// Both folders of `name` are right.
fn assert_ready(c: &TestCore, name: &str) {
    let packed = contents(&store(c).join("plugins").join(name), &[]);
    assert!(!packed.is_empty());
    assert_eq!(contents(&plugin_on(c, name), &["plugin.json"]), packed);
    assert!(plugin_on(c, name).join("plugin.json").is_file());
    assert_eq!(files_under(&folder(c, "off").join(name)).len(), 1);
    let off: Value = serde_json::from_slice(&fs::read(off_file(c, name)).unwrap()).unwrap();
    assert_eq!(off, json!({ "exclude": [name] }));
}

fn log(c: &TestCore) -> String {
    fs::read_to_string(c.data_dir().join("logs/core.log")).unwrap()
}

/// As [`core_with_plugins`], for one agent whose kind is given folders.
fn core_with_folders() -> (TestCore, String, FakePlugins, String, String) {
    let (c, cookie, fake, ids) = core_with_agents(&["agy"]);
    fake.use_folders("agy");
    let market = add_market(&c, &cookie, &["jira", "jenkins"]);
    install_ok(&c, &cookie, &market, "jira");
    install_ok(&c, &cookie, &market, "jenkins");
    (c, cookie, fake, ids[0].clone(), market)
}

#[test]
fn folders_are_ready_after_an_install() {
    let (c, _, fake, _, _) = core_with_folders();
    for name in ["jira", "jenkins"] {
        assert_ready(&c, name);
    }
    assert_eq!(
        fake.converted(),
        ["jira", "jenkins"].map(|name| plugin_on(&c, name))
    );
    assert_eq!(names_in(&folder(&c, "")), ["off", "on"]);

    // Nobody needs them.
    let (c, cookie, fake, _) = core_with_agents(&["claude"]);
    fake.use_folders("agy");
    let market = add_market(&c, &cookie, &["jira"]);
    install_ok(&c, &cookie, &market, "jira");
    assert!(names_in(&folder(&c, "")).is_empty());
    assert!(fake.converted().is_empty());
}

#[test]
fn an_install_outlives_a_failed_conversion() {
    let (c, cookie, fake, _) = core_with_agents(&["agy"]);
    fake.use_folders("agy");
    fake.fail("agy", "convert", "agy cannot have it");
    let market = add_market(&c, &cookie, &["jira"]);
    install_ok(&c, &cookie, &market, "jira");
    assert_eq!(names_in(&store(&c).join("plugins")), ["jira"]);
    assert!(names_in(&folder(&c, "on")).is_empty());
    assert_eq!(names_in(&folder(&c, "")), ["off", "on"]);
    assert_eq!(names_in(&folder(&c, "off")), ["jira"]);
    assert!(log(&c).contains("agy cannot have it"), "{}", log(&c));
}

#[test]
fn a_restart_puts_the_folders_right() {
    let (mut c, _, fake, _, _) = core_with_folders();
    // Untouched, nothing is made again.
    c.restart();
    assert_eq!(fake.converted().len(), 2);

    let gone = [folder(&c, "on/jira"), folder(&c, "off/jira")];
    for gone in gone {
        fs::remove_dir_all(gone).unwrap();
    }
    for more in ["on/old/x", "off/old/x", ".tmp-1/x"] {
        fs::create_dir_all(folder(&c, more)).unwrap();
    }
    let marker = plugin_on(&c, "jenkins").join(".alweice-hub.json");
    let text = fs::read_to_string(&marker).unwrap();
    assert!(text.contains("2027-01-15"));
    fs::write(&marker, text.replace("2027-01-15", "2026-01-15")).unwrap();
    fs::write(plugin_on(&c, "jenkins").join("skills/a/SKILL.md"), "old").unwrap();
    c.restart();
    for name in ["jira", "jenkins"] {
        assert_ready(&c, name);
    }
    assert_eq!(names_in(&folder(&c, "")), ["off", "on"]);
    for kind in ["on", "off"] {
        assert_eq!(names_in(&folder(&c, kind)), ["jenkins", "jira"]);
    }
    assert_eq!(fake.converted().len(), 4);
}

#[test]
fn folders_go_with_the_plugin() {
    let (c, cookie, fake, _, _) = core_with_folders();
    fake.fail("agy", "remove", "agy said no");
    assert!(uninstall(&c, &cookie, "jira").is_some());
    assert_ready(&c, "jira");

    fake.mend("agy", "remove");
    assert_eq!(uninstall(&c, &cookie, "jira"), None);
    for kind in ["on", "off"] {
        assert_eq!(names_in(&folder(&c, kind)), ["jenkins"]);
    }
    assert_eq!(names_in(&folder(&c, "")), ["off", "on"]);
}
