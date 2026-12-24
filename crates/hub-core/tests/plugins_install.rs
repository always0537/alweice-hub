//! `/api/plugins/installed*` (PRD-53): installing, switching and removing plugins. Marketplaces
//! are Git repositories on this machine and the agents' plugins are in memory
//! (`common::plugins`); no real CLI and no real account is ever touched.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::time::Duration;

use common::live::wait_until;
use common::machines::browser;
use common::plugins::{
    FakePlugins, INSTALLED, Repo, SKILL, add, agent, assert_error, core_with, core_with_agents,
    ended, found, install as put_in_store, job, jobs, list, marketplaces, names_in, plugins_dir,
    row, started, states, store,
};
use common::{Resp, TestCore};
use hub_platform::testing::write_fake_cli;
use serde_json::{Value, json};

const JIRA: (&str, &str) = ("jira/skills/a/SKILL.md", SKILL);
const MCP: &str = r#"{"mcpServers":{"odd":{"command":"x"}}}"#;

/// A marketplace called `name` offering each of `plugins` from the folder of its name.
fn offering(name: &str, plugins: &[&str]) -> Value {
    let plugin = |name: &&str| json!({ "name": name, "source": format!("./{name}") });
    let plugins: Vec<Value> = plugins.iter().map(plugin).collect();
    json!({ "name": name, "plugins": plugins })
}

/// Adds a marketplace called `name` that offers `jira`; its id.
fn add_jira(c: &TestCore, cookie: &str, name: &str) -> String {
    let repo = Repo::market(c, name, &offering(name, &["jira"]), &[JIRA]);
    add(c, cookie, &repo.url())
}

fn install(c: &TestCore, cookie: &str, marketplace: &str, plugin: &str) -> Resp {
    let body = json!({ "marketplace": marketplace, "plugin": plugin }).to_string();
    browser(c, cookie, "POST", INSTALLED, Some(&body))
}

/// Every call so far that changes an agent.
fn changes(fake: &FakePlugins) -> Vec<String> {
    let mut calls = fake.calls();
    calls.retain(|call| !call.ends_with(" list"));
    calls
}

/// The plugins in the store.
fn in_store(c: &TestCore) -> Vec<String> {
    names_in(&store(c).join("plugins"))
}

#[test]
fn installs_in_every_agent() {
    let (c, cookie, fake, ids) = core_with_agents(&["claude", "codex"]);
    let work = c.home().join(".claude-work");
    fs::create_dir(&work).unwrap();
    agent(&c, "claude", "C", Some(&work));
    let market = add_jira(&c, &cookie, "qa");
    let held = fake.hold("codex", "turn_on");

    // The name in another case is the same plugin.
    let id = started(&install(&c, &cookie, &market, "JIRA"));
    wait_until("codex to be asked", || {
        fake.calls()
            .contains(&"codex turn_on jira reinstall".into())
    });
    assert_eq!(
        jobs(&c, &cookie),
        [json!({
            "id": id, "kind": "install", "plugin": "jira", "marketplace": market,
            "agent": null, "url": null, "state": "running", "step": "installing",
            "error": null, "failures": [],
        })]
    );
    held.add_permits(1);
    assert_eq!(ended(&c, &cookie, &id), None);

    // One after another, by name: `A`, `B`, `C`.
    assert_eq!(
        changes(&fake),
        [
            "claude turn_on jira reinstall",
            "codex turn_on jira reinstall",
            "claude turn_on jira reinstall"
        ]
    );
    let listed = list(&c, &cookie);
    assert_eq!(listed["agents"][0]["id"], ids[0].as_str());
    assert_eq!(row(&listed, "jira")["installed"], true);
    assert_eq!(states(&listed, "jira"), ["on", "on", "on"]);
    let folder = store(&c).join("plugins").join("jira");
    assert_eq!(
        fs::read_to_string(folder.join("skills/a/SKILL.md")).unwrap(),
        SKILL
    );
    let marker = fs::read(folder.join(".alweice-hub.json")).unwrap();
    let hub_id = hub_core::store::hub_id(&c.db()).unwrap().unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&marker).unwrap(),
        json!({
            "plugin": "jira", "marketplace": market, "marketplaceName": "qa",
            "commit": marketplaces(&c)[0]["commit"], "packedAt": "2027-01-15T08:00:00Z",
            "hub": hub_id,
        })
    );
    assert!(names_in(&plugins_dir(&c, "work")).is_empty());
}

#[test]
fn installs_that_are_refused() {
    let (c, cookie, fake, _) = core_with_agents(&["claude"]);
    let mut names = vec!["good", "own", "Taken", "with-agents", "empty", "broken"];
    names.extend(["needs-settings", "needs-others", "server", "npm"]);
    let mut market = offering("qa", &names);
    let plugins = market["plugins"].as_array_mut().unwrap();
    plugins[6]["userConfig"] = json!({ "token": {} });
    plugins[7]["dependencies"] = json!(["other"]);
    plugins[9]["source"] = json!({ "source": "npm", "package": "x" });
    let mut files: Vec<(String, &str)> = names
        .iter()
        .filter(|name| !["empty", "npm"].contains(name))
        .map(|name| (format!("{name}/skills/a/SKILL.md"), SKILL))
        .collect();
    files.push(("with-agents/agents/x.md".into(), "x"));
    files.push(("empty/README.md".into(), "x"));
    files.push(("broken/.claude-plugin/plugin.json".into(), "{"));
    files.push(("server/.mcp.json".into(), MCP));
    let files: Vec<(&str, &str)> = files.iter().map(|(path, text)| (&**path, *text)).collect();
    let id = add(&c, &cookie, &Repo::market(&c, "qa", &market, &files).url());
    put_in_store(&c, &id, "own", &[("skills/a/SKILL.md", SKILL)]);
    put_in_store(&c, "01ANOTHER", "taken", &[("skills/a/SKILL.md", SKILL)]);
    fake.put("claude", found("good", false, false));
    fake.cannot_use("claude", "odd");

    for body in ["[]", "{}", r#"{"marketplace":"x"}"#, r#"{"plugin":"x"}"#] {
        let r = browser(&c, &cookie, "POST", INSTALLED, Some(body));
        assert_error(&r, 400, "BAD_REQUEST");
    }
    for (market, name, status, code) in [
        ("01NOSUCH", "good", 404, "NOT_FOUND"),
        (&id, "none", 404, "NOT_FOUND"),
        (&id, "own", 409, "ALREADY_INSTALLED"),
        (&id, "OWN", 409, "ALREADY_INSTALLED"),
        (&id, "Taken", 409, "SAME_NAME"),
        (&id, "with-agents", 409, "CANT_INSTALL"),
        (&id, "needs-settings", 409, "CANT_INSTALL"),
        (&id, "needs-others", 409, "CANT_INSTALL"),
        (&id, "empty", 409, "CANT_INSTALL"),
        (&id, "npm", 409, "CANT_INSTALL"),
        (&id, "broken", 409, "CANT_INSTALL"),
        // Someone else's is there; its server does not load.
        (&id, "good", 409, "NO_AGENTS"),
        (&id, "server", 409, "NO_AGENTS"),
    ] {
        let r = install(&c, &cookie, market, name);
        assert_error(&r, status, code);
        let message = r.json()["error"]["message"].clone();
        match code {
            "ALREADY_INSTALLED" => assert_eq!(message, "This plugin is already installed."),
            "SAME_NAME" => assert_eq!(message, "Another plugin with this name is installed."),
            "CANT_INSTALL" => assert_eq!(message, "This plugin can't be installed."),
            "NO_AGENTS" => assert_eq!(message, "No agent can take this plugin."),
            _ => {}
        }
    }
    fs::remove_dir_all(c.bin()).unwrap();
    assert_error(&install(&c, &cookie, &id, "good"), 409, "NO_AGENTS");
    assert!(jobs(&c, &cookie).is_empty());
    assert!(changes(&fake).is_empty());
    assert_eq!(in_store(&c), ["own", "taken"]);
}

#[test]
fn skips_the_agents_that_cannot() {
    let (c, cookie, fake, _) = core_with_agents(&["claude", "codex", "agy"]);
    let away = c.home().join(".claude-away");
    fs::create_dir(&away).unwrap();
    agent(&c, "claude", "D", Some(&away));
    fs::remove_dir(&away).unwrap();
    let files = [JIRA, ("jira/.mcp.json", MCP)];
    let repo = Repo::market(&c, "qa", &offering("qa", &["jira"]), &files);
    let market = add(&c, &cookie, &repo.url());
    fake.cannot_use("codex", "odd");
    fake.put("agy", found("jira", false, true));

    let id = started(&install(&c, &cookie, &market, "jira"));
    assert_eq!(ended(&c, &cookie, &id), None);
    assert_eq!(changes(&fake), ["claude turn_on jira reinstall"]);
    assert_eq!(
        states(&list(&c, &cookie), "jira"),
        ["on", "cant_use", "outside_on", "unavailable"]
    );
    assert_eq!(fake.plugins("agy"), [found("jira", false, true)]);
}

#[test]
fn one_agent_fails() {
    let (c, cookie, fake, ids) = core_with_agents(&["claude", "codex", "agy"]);
    let market = add_jira(&c, &cookie, "qa");
    fake.fail("codex", "turn_on", "codex said no to me@example.com");
    let id = started(&install(&c, &cookie, &market, "jira"));
    let failed = ended(&c, &cookie, &id).unwrap();
    assert_eq!(failed["state"], "failed");
    assert_eq!(failed["step"], Value::Null);
    assert_eq!(
        failed["error"],
        json!({ "code": "AGENTS_FAILED", "message": "Couldn't change B" })
    );
    assert_eq!(
        failed["failures"],
        json!([{ "agent": ids[1], "message": "codex said no to [email]" }])
    );
    let listed = list(&c, &cookie);
    assert_eq!(row(&listed, "jira")["installed"], true);
    assert_eq!(states(&listed, "jira"), ["on", "off", "on"]);
}

#[test]
fn an_agent_that_cannot_be_read_is_tried() {
    let (c, cookie, fake, _) = core_with_agents(&["claude"]);
    let market = add_jira(&c, &cookie, "qa");
    fake.fail("claude", "list", "cannot read it");
    let id = started(&install(&c, &cookie, &market, "jira"));
    assert_eq!(ended(&c, &cookie, &id), None);
    assert_eq!(changes(&fake), ["claude turn_on jira reinstall"]);
}

#[test]
fn installs_again_after_the_store_lost_it() {
    let (c, cookie, fake, _) = core_with_agents(&["claude"]);
    let market = add_jira(&c, &cookie, "qa");
    let id = started(&install(&c, &cookie, &market, "jira"));
    assert_eq!(ended(&c, &cookie, &id), None);
    fs::remove_dir_all(store(&c).join("plugins").join("jira")).unwrap();
    let listed = list(&c, &cookie);
    assert_eq!(row(&listed, "jira")["installed"], false);
    assert_eq!(states(&listed, "jira"), ["leftover"]);

    let id = started(&install(&c, &cookie, &market, "jira"));
    assert_eq!(ended(&c, &cookie, &id), None);
    assert_eq!(changes(&fake), ["claude turn_on jira reinstall"; 2]);
    let listed = list(&c, &cookie);
    assert_eq!(row(&listed, "jira")["installed"], true);
    assert_eq!(states(&listed, "jira"), ["on"]);
}

#[test]
fn a_pack_that_fails() {
    let (c, cookie, fake, _) = core_with_agents(&["claude"]);
    let mut market = offering("qa", &["jira"]);
    market["plugins"][0]["skills"] = json!(["./more/a"]);
    let files = [JIRA, ("jira/more/a/SKILL.md", SKILL)];
    let market = add(&c, &cookie, &Repo::market(&c, "qa", &market, &files).url());
    let id = started(&install(&c, &cookie, &market, "jira"));
    let failed = ended(&c, &cookie, &id).unwrap();
    assert_eq!(
        failed["error"],
        json!({ "code": "INTERNAL", "message": "two skills are called a" })
    );
    assert_eq!(failed["failures"], json!([]));
    assert_eq!(row(&list(&c, &cookie), "jira")["installed"], false);
    assert!(in_store(&c).is_empty());
    assert!(changes(&fake).is_empty());
}

#[test]
fn the_same_install_twice() {
    let (c, cookie, fake, _) = core_with_agents(&["claude"]);
    let market = add_jira(&c, &cookie, "qa");
    let held = fake.hold("claude", "turn_on");
    let id = started(&install(&c, &cookie, &market, "jira"));
    // Also once it is in the store.
    wait_until("claude to be asked", || !changes(&fake).is_empty());
    assert_eq!(started(&install(&c, &cookie, &market, "jira")), id);
    assert_eq!(jobs(&c, &cookie).len(), 1);
    held.add_permits(9);
    assert_eq!(ended(&c, &cookie, &id), None);
    assert_eq!(changes(&fake).len(), 1);
    let r = install(&c, &cookie, &market, "jira");
    assert_error(&r, 409, "ALREADY_INSTALLED");
}

#[test]
fn the_same_name_twice() {
    let (c, cookie, fake, _) = core_with_agents(&["claude"]);
    let files = [JIRA, ("other/skills/a/SKILL.md", SKILL)];
    let repo = Repo::market(&c, "one", &offering("one", &["jira", "other"]), &files);
    let one = add(&c, &cookie, &repo.url());
    let two = add_jira(&c, &cookie, "two");
    // Keeps the two below waiting.
    let held = fake.hold("claude", "turn_on");
    started(&install(&c, &cookie, &one, "other"));
    let first = started(&install(&c, &cookie, &one, "jira"));
    let second = started(&install(&c, &cookie, &two, "jira"));
    assert_ne!(first, second);
    assert_eq!(job(&c, &cookie, &second).unwrap()["state"], "waiting");
    held.add_permits(9);
    let failed = ended(&c, &cookie, &second).unwrap();
    assert_eq!(
        failed["error"],
        json!({ "code": "SAME_NAME", "message": "Another plugin with this name is installed." })
    );
    assert_eq!(job(&c, &cookie, &first), None);
    let listed = list(&c, &cookie);
    let rows = listed["plugins"].as_array().unwrap();
    let is_installed = |market: &str| {
        let is_it = |row: &&Value| row["name"] == "jira" && row["marketplace"] == market;
        rows.iter().find(is_it).unwrap()["installed"] == true
    };
    assert!(is_installed(&one) && !is_installed(&two));
}

#[test]
fn an_install_that_takes_too_long() {
    let fake = FakePlugins::default();
    let (c, cookie) = core_with(|c| {
        c.plugin_drivers = Some(fake.drivers());
        c.plugin_job_limit = Some(Duration::from_secs(5));
    });
    for (kind, name) in [("claude", "A"), ("codex", "B")] {
        write_fake_cli(&c.bin(), kind, "1.0.0").unwrap();
        agent(&c, kind, name, None);
    }
    let market = add_jira(&c, &cookie, "qa");
    let held = fake.hold("codex", "turn_on");
    let id = started(&install(&c, &cookie, &market, "jira"));
    let failed = ended(&c, &cookie, &id).unwrap();
    assert_eq!(failed["error"]["code"], "TIMED_OUT");
    held.add_permits(9);
    let listed = list(&c, &cookie);
    assert_eq!(row(&listed, "jira")["installed"], true);
    assert_eq!(states(&listed, "jira"), ["on", "off"]);
}
