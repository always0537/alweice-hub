#![cfg(feature = "testing")]

mod common;

use std::fs;
use std::path::PathBuf;

use common::machines::browser;
use common::plugins::{
    FakePlugins, INSTALLED, Repo, SKILL, add, core_with_agents, ended, list, marketplaces,
    names_in, offering, plugins_dir, refresh, row, started, states, store,
};
use common::{Resp, TestCore};
use hub_agent::plugins::Marker;
use serde_json::{Value, json};

fn install(c: &TestCore, cookie: &str, marketplace: &str, plugin: &str) {
    let body = json!({ "marketplace": marketplace, "plugin": plugin }).to_string();
    let id = started(&browser(c, cookie, "POST", INSTALLED, Some(&body)));
    assert_eq!(ended(c, cookie, &id), None, "{plugin}");
}

fn pending(c: &TestCore) -> Vec<String> {
    let db = c.db();
    let mut rows = db
        .prepare("SELECT agent_id || ' ' || plugin || ' ' || is_on FROM plugin_pending ORDER BY 1")
        .unwrap();
    let rows = rows.query_map([], |r| r.get(0)).unwrap();
    rows.map(Result::unwrap).collect()
}

fn post(c: &TestCore, cookie: &str, path: &str) -> Resp {
    browser(
        c,
        cookie,
        "POST",
        &format!("{INSTALLED}/{path}"),
        Some("{}"),
    )
}

struct Hub {
    c: TestCore,
    cookie: String,
    fake: FakePlugins,
    repo: Repo,
    market: String,
    version: usize,
}

const KINDS: [&str; 3] = ["claude", "codex", "agy"];

impl Hub {
    fn new() -> Hub {
        let (c, cookie, fake, _) = core_with_agents(&KINDS);
        fake.turn_on_copies("codex");
        fake.have_one_per_name("agy");
        let repo = Repo::market(&c, "qa", &offering("qa", &["jira"]), &[]);
        let mut hub = Hub {
            c,
            cookie,
            fake,
            repo,
            market: String::new(),
            version: 0,
        };
        hub.commit(&[]);
        hub.market = add(&hub.c, &hub.cookie, &hub.repo.url());
        install(&hub.c, &hub.cookie, &hub.market, "jira");
        hub
    }

    fn commit(&mut self, more: &[(&str, &str)]) {
        self.version += 1;
        let manifest = json!({ "version": format!("{}.0.0", self.version) }).to_string();
        let skill = format!("{SKILL}{}", self.version);
        let mut files = vec![
            ("jira/.claude-plugin/plugin.json", manifest.as_str()),
            ("jira/skills/a/SKILL.md", skill.as_str()),
        ];
        files.extend(more);
        self.repo.commit(&files);
    }

    fn offer_newer(&mut self, more: &[(&str, &str)]) {
        self.commit(more);
        let job = started(&refresh(&self.c, &self.cookie, &self.market));
        assert_eq!(ended(&self.c, &self.cookie, &job), None);
    }

    fn packed(&self) -> Marker {
        Marker::read(&store(&self.c).join("plugins/jira")).unwrap()
    }

    fn in_store(&self) -> String {
        let skill = store(&self.c).join("plugins/jira/skills/a/SKILL.md");
        let text = fs::read_to_string(skill).unwrap();
        text.strip_prefix(SKILL).unwrap().to_string()
    }

    fn copy(&self, kind: &str) -> Option<(bool, bool)> {
        let plugins = self.fake.plugins(kind);
        let own = plugins.iter().find(|p| p.name == "jira" && p.ours)?;
        Some((own.packed == Some(self.packed()), own.enabled))
    }

    fn folder(&self) -> PathBuf {
        plugins_dir(&self.c, "projects/on/jira/.agents/plugins/jira")
    }

    fn has_new_folder(&self) -> bool {
        Marker::read(&self.folder()) == Some(self.packed())
    }

    fn changes(&self, before: usize) -> Vec<String> {
        let mut calls = self.fake.calls().split_off(before);
        calls.retain(|call| !call.ends_with(" list"));
        calls
    }

    fn pending(&self) -> Vec<String> {
        pending(&self.c)
    }
}

#[test]
fn updates_every_agent() {
    let mut hub = Hub::new();
    assert_eq!(hub.copy("codex"), Some((true, true)));
    hub.offer_newer(&[]);
    let calls = hub.fake.calls().len();
    let id = started(&post(&hub.c, &hub.cookie, "JIRA/update"));
    assert_eq!(ended(&hub.c, &hub.cookie, &id), None);

    assert_eq!(hub.in_store(), "2");
    let packed = hub.packed();
    assert_eq!(marketplaces(&hub.c)[0]["commit"], packed.commit.as_str());
    assert_eq!(
        (&*packed.plugin, &packed.marketplace),
        ("jira", &hub.market)
    );
    assert_eq!(hub.copy("codex"), Some((true, true)));
    assert_eq!(hub.copy("agy"), Some((true, true)));
    assert!(hub.has_new_folder());
    assert_eq!(
        hub.changes(calls),
        [
            "codex install_copy jira",
            "codex set_on jira true",
            "agy convert jira",
            "agy install_copy jira",
            "agy set_on jira true",
        ]
    );
    assert!(hub.pending().is_empty());
    let listed = list(&hub.c, &hub.cookie);
    assert_eq!(states(&listed, "jira"), ["on", "on", "on"]);
    let row = row(&listed, "jira");
    assert_eq!(row["update"], Value::Null);
    assert_eq!(row["version"], "2.0.0");
    assert_eq!(names_in(&store(&hub.c)), [".claude-plugin", "plugins"]);
    assert!(names_in(&plugins_dir(&hub.c, "work")).is_empty());
}
