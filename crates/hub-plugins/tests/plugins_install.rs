#![cfg(feature = "testing")]

mod common;

use std::fs;

use common::live::wait_until;
use common::machines::browser;
use common::plugins::{
    FakePlugins, INSTALLED, Repo, SKILL, add, agent, core_with_agents, ended, jobs, list,
    marketplaces, names_in, plugins_dir, row, started, states, store,
};
use common::{Resp, TestCore};
use serde_json::{Value, json};

const JIRA: (&str, &str) = ("jira/skills/a/SKILL.md", SKILL);

fn offering(name: &str, plugins: &[&str]) -> Value {
    let plugin = |name: &&str| json!({ "name": name, "source": format!("./{name}") });
    let plugins: Vec<Value> = plugins.iter().map(plugin).collect();
    json!({ "name": name, "plugins": plugins })
}

fn add_jira(c: &TestCore, cookie: &str, name: &str) -> String {
    let repo = Repo::market(c, name, &offering(name, &["jira"]), &[JIRA]);
    add(c, cookie, &repo.url())
}

fn install(c: &TestCore, cookie: &str, marketplace: &str, plugin: &str) -> Resp {
    let body = json!({ "marketplace": marketplace, "plugin": plugin }).to_string();
    browser(c, cookie, "POST", INSTALLED, Some(&body))
}

fn switch(c: &TestCore, cookie: &str, plugin: &str, agent: &str, on: bool) -> Resp {
    let path = format!("{INSTALLED}/{plugin}/agents/{agent}");
    browser(
        c,
        cookie,
        "PUT",
        &path,
        Some(&json!({ "on": on }).to_string()),
    )
}

fn uninstall(c: &TestCore, cookie: &str, plugin: &str) -> Resp {
    browser(c, cookie, "DELETE", &format!("{INSTALLED}/{plugin}"), None)
}

fn install_jira(c: &TestCore, cookie: &str, marketplace: &str) {
    let id = started(&install(c, cookie, marketplace, "jira"));
    assert_eq!(ended(c, cookie, &id), None);
}

fn changes(fake: &FakePlugins) -> Vec<String> {
    let mut calls = fake.calls();
    calls.retain(|call| !call.ends_with(" list"));
    calls
}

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

    let id = started(&install(&c, &cookie, &market, "JIRA"));
    wait_until("codex to be asked", || {
        fake.calls()
            .contains(&"codex turn_on jira reinstall".into())
    });
    assert_eq!(
        jobs(&c, &cookie),
        [json!({
            "id": id, "kind": "install", "plugin": "jira", "marketplace": market,
            "agent": null, "project": null, "url": null, "state": "running",
            "step": "installing",
            "error": null, "failures": [],
        })]
    );
    held.add_permits(1);
    assert_eq!(ended(&c, &cookie, &id), None);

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
    let marker: Value = serde_json::from_slice(&marker).unwrap();
    let hub_id = hub_base::store::hub_id(&c.db()).unwrap().unwrap();
    assert_eq!(marker["content"].as_str().unwrap().len(), 64);
    assert_eq!(
        marker,
        json!({
            "plugin": "jira", "marketplace": market, "marketplaceName": "qa",
            "commit": marketplaces(&c)[0]["commit"], "packedAt": "2027-01-15T08:00:00Z",
            "hub": hub_id, "content": marker["content"],
        })
    );
    assert!(names_in(&plugins_dir(&c, "work")).is_empty());
}

#[test]
fn removes_from_every_agent() {
    let (c, cookie, fake, ids) = core_with_agents(&["claude", "codex", "agy"]);
    let market = add_jira(&c, &cookie, "qa");
    install_jira(&c, &cookie, &market);
    let id = started(&switch(&c, &cookie, "jira", &ids[1], false));
    assert_eq!(ended(&c, &cookie, &id), None);
    fake.take("agy", "jira");
    let before = changes(&fake).len();

    let held = fake.hold("codex", "remove");
    let id = started(&uninstall(&c, &cookie, "JIRA"));
    wait_until("codex to be asked", || {
        changes(&fake).last().unwrap() == "codex remove jira"
    });
    assert_eq!(started(&uninstall(&c, &cookie, "jira")), id);
    assert_eq!(
        jobs(&c, &cookie),
        [json!({
            "id": id, "kind": "remove", "plugin": "jira", "marketplace": market,
            "agent": null, "project": null, "url": null, "state": "running",
            "step": "removing",
            "error": null, "failures": [],
        })]
    );
    assert_eq!(in_store(&c), ["jira"]);
    held.add_permits(1);
    assert_eq!(ended(&c, &cookie, &id), None);
    assert_eq!(
        changes(&fake)[before..],
        ["claude remove jira", "codex remove jira"]
    );
    assert!(in_store(&c).is_empty());
    let listed = list(&c, &cookie);
    assert_eq!(row(&listed, "jira")["installed"], false);
    assert_eq!(row(&listed, "jira")["install"], "yes");
    assert_eq!(states(&listed, "jira"), ["unknown", "unknown", "unknown"]);
    for kind in ["claude", "codex", "agy"] {
        assert_eq!(fake.ours(kind, "jira"), None, "{kind}");
    }
    install_jira(&c, &cookie, &market);
}
