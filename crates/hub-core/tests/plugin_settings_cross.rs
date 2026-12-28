//! What is set for the plugins of an agent (PRD-64) goes when the agent is removed. The other tests
//! of the settings are in hub-plugins.

#![cfg(feature = "test-hooks")]

mod common;

use common::machines::{browser, with_token};
use common::plugins::{
    FakePlugins, INSTALLED, Repo, SKILL, add, core_with_agents_and, ended, own, started,
};
use common::{Resp, TestCore};
use serde_json::{Value, json};

/// Keeps no copy; keeps one, which is on once it is installed; goes by name alone, without off.
const KINDS: [&str; 3] = ["claude", "codex", "agy"];
const CLAUDE: usize = 0;
const CODEX: usize = 1;
const AGY: usize = 2;

/// An agent of each of [`KINDS`], `A` to `C`, and the marketplace `qa`, which offers `jira` and
/// `wiki`. Nothing is installed.
struct Hub {
    c: TestCore,
    cookie: String,
    fake: FakePlugins,
    ids: Vec<String>,
    market: String,
}

impl Hub {
    fn new() -> Hub {
        Hub::with(|_| {})
    }

    fn with(configure: impl FnOnce(&mut TestCore)) -> Hub {
        let (c, cookie, fake, ids) = core_with_agents_and(&KINDS, configure);
        fake.turn_on_copies("codex");
        fake.have_one_per_name("agy");
        let plugin = |name: &str| json!({ "name": name, "source": format!("./{name}") });
        let offered = json!({ "name": "qa", "plugins": [plugin("jira"), plugin("wiki")] });
        let files = ["jira/skills/a/SKILL.md", "wiki/skills/a/SKILL.md"].map(|path| (path, SKILL));
        let repo = Repo::market(&c, "qa", &offered, &files);
        let market = add(&c, &cookie, &repo.url());
        Hub {
            c,
            cookie,
            fake,
            ids,
            market,
        }
    }

    fn post(&self, path: &str, body: Value) -> Resp {
        browser(&self.c, &self.cookie, "POST", path, Some(&body.to_string()))
    }

    /// How the job a request started failed.
    fn ended(&self, r: &Resp) -> Option<Value> {
        ended(&self.c, &self.cookie, &started(r))
    }

    fn install(&self, plugin: &str) -> Option<Value> {
        let body = json!({ "marketplace": self.market, "plugin": plugin });
        self.ended(&self.post(INSTALLED, body))
    }

    fn uninstall(&self, plugin: &str) -> Option<Value> {
        let path = format!("{INSTALLED}/{plugin}");
        self.ended(&browser(&self.c, &self.cookie, "DELETE", &path, None))
    }

    fn press(&self, agent: usize, plugin: &str, on: bool) -> Resp {
        let path = format!("{INSTALLED}/{plugin}/agents/{}", self.ids[agent]);
        let body = json!({ "on": on }).to_string();
        browser(&self.c, &self.cookie, "PUT", &path, Some(&body))
    }

    fn switch(&self, agent: usize, plugin: &str, on: bool) -> Option<Value> {
        self.ended(&self.press(agent, plugin, on))
    }

    fn move_in(&self, agents: &[usize], plugin: &str) -> Option<Value> {
        let ids: Vec<&String> = agents.iter().map(|at| &self.ids[*at]).collect();
        let body = json!({ "marketplace": self.market, "plugin": plugin, "agents": ids });
        self.ended(&self.post("/api/plugins/move", body))
    }

    /// `A jira on` for everything that is set.
    fn set(&self) -> Vec<String> {
        let db = self.c.db();
        let sql = "SELECT agents.name || ' ' || plugin || iif(is_on, ' on', ' off')
                   FROM plugin_settings JOIN agents ON agents.id = agent_id ORDER BY 1";
        let mut rows = db.prepare(sql).unwrap();
        let rows = rows.query_map([], |r| r.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    }

    /// Sets it behind the core's back.
    fn put_setting(&self, agent: usize, plugin: &str, on: bool) {
        let sql = "INSERT OR REPLACE INTO plugin_settings (agent_id, plugin, is_on)
                   VALUES (?1, ?2, ?3)";
        let row = (&self.ids[agent], plugin, on);
        self.c.db().execute(sql, row).unwrap();
    }
}

#[test]
fn settings_go_with_the_plugin() {
    let hub = Hub::new();
    // What an earlier one left all the same.
    hub.put_setting(CODEX, "Jira", false);
    hub.put_setting(CODEX, "wiki", false);
    hub.fake.fail_times("codex", "turn_on", "codex said no", 1);
    assert!(hub.install("jira").is_some());
    assert_eq!(hub.set(), ["A jira on", "B wiki off", "C jira on"]);
    hub.fake
        .put("claude", own("wiki", Some("qa"), "1.0.0", true));
    hub.fake
        .fail_times("codex", "install_copy", "codex said no", 2);
    assert!(hub.move_in(&[CLAUDE], "wiki").is_some());
    let set = ["A jira on", "A wiki on", "C jira on", "C wiki on"];
    assert_eq!(hub.set(), set);

    let path = format!("/api/agents/{}", hub.ids[AGY]);
    assert_eq!(with_token(&hub.c, "DELETE", &path, None).status, 204);
    assert_eq!(hub.set(), ["A jira on", "A wiki on"]);

    assert_eq!(hub.switch(CLAUDE, "jira", false), None);
    assert_eq!(hub.uninstall("jira"), None);
    assert_eq!(hub.set(), ["A wiki on"]);
    assert_eq!(hub.install("jira"), None);
    assert_eq!(hub.set(), ["A jira on", "A wiki on", "B jira on"]);
}
