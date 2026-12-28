//! Updating installed plugins (PRD-55) on another machine. The other tests of the updates are in
//! hub-plugins.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;

use common::TestCore;
use common::machines::{browser, connect_to, with_token};
use common::plugins::{
    FakePlugins, INSTALLED, Repo, SKILL, add, assert_error, core_with_agents, ended, jobs, refresh,
    started, store,
};
use hub_agent::plugins::Marker;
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

/// Three agents, `A` to `C`: one that keeps no copy, one where a copy that is installed is on,
/// and one with folders and without off. `jira` 1 is installed in all of them.
struct Hub {
    c: TestCore,
    cookie: String,
    fake: FakePlugins,
    ids: Vec<String>,
    repo: Repo,
    market: String,
    version: usize,
}

const KINDS: [&str; 3] = ["claude", "codex", "agy"];

impl Hub {
    fn new() -> Hub {
        let (c, cookie, fake, ids) = core_with_agents(&KINDS);
        fake.turn_on_copies("codex");
        fake.have_one_per_name("agy");
        let repo = Repo::market(&c, "qa", &offering(&["jira"]), &[]);
        let mut hub = Hub {
            c,
            cookie,
            fake,
            ids,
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

    /// The marketplace has another version now, with these files too.
    fn offer_newer(&mut self, more: &[(&str, &str)]) {
        self.commit(more);
        let job = started(&refresh(&self.c, &self.cookie, &self.market));
        assert_eq!(ended(&self.c, &self.cookie, &job), None);
    }

    fn packed(&self) -> Marker {
        Marker::read(&store(&self.c).join("plugins/jira")).unwrap()
    }

    /// The version of the skill in the store.
    fn in_store(&self) -> String {
        let skill = store(&self.c).join("plugins/jira/skills/a/SKILL.md");
        let text = fs::read_to_string(skill).unwrap();
        text.strip_prefix(SKILL).unwrap().to_string()
    }

    /// Whether the copy of `kind` is what the store holds, and whether it is on; `None` without
    /// one.
    fn copy(&self, kind: &str) -> Option<(bool, bool)> {
        let plugins = self.fake.plugins(kind);
        let own = plugins.iter().find(|p| p.name == "jira" && p.ours)?;
        Some((own.packed == Some(self.packed()), own.enabled))
    }
}

fn failures(failed: &Option<Value>) -> &Value {
    let failed = failed.as_ref().unwrap();
    assert_eq!(failed["error"]["code"], "AGENTS_FAILED", "{failed}");
    &failed["failures"]
}

#[test]
fn on_another_machine() {
    let mut there = Hub::new();
    there.offer_newer(&[]);
    let mut here = Hub::new();
    here.offer_newer(&[]);
    connect_to(&here.c, "m1", &there.c);
    let calls = here.fake.calls();
    let settle = format!("agents/{}/settle", there.ids[1]);
    let path = |rest: &str| format!("/api/machines/m1/api/plugins/installed/jira/{rest}");
    for rest in ["update", settle.as_str()] {
        let r = with_token(&here.c, "POST", &path(rest), Some("{}"));
        assert_error(&r, 403, "BROWSER_ONLY");
    }
    assert!(jobs(&there.c, &there.cookie).is_empty());
    there.fake.fail_times("codex", "install_copy", "no", 2);
    let r = browser(&here.c, &here.cookie, "POST", &path("update"), Some("{}"));
    failures(&ended(&there.c, &there.cookie, &started(&r)));
    assert_eq!(there.in_store(), "2");
    let r = browser(&here.c, &here.cookie, "POST", &path(&settle), Some("{}"));
    assert_eq!(ended(&there.c, &there.cookie, &started(&r)), None);
    assert_eq!(there.copy("codex"), Some((true, true)));
    assert_eq!(here.in_store(), "1");
    assert_eq!(here.fake.calls(), calls);
}
