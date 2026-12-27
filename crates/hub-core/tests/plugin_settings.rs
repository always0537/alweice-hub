//! Which plugins are on is kept in the Hub, and the agents are brought back to it (PRD-64).
//! Marketplaces are Git repositories on this machine and the agents' plugins are in memory
//! (`common::plugins`); no real CLI and no real account is ever touched.

#![cfg(feature = "test-hooks")]

mod common;

use std::time::Duration;

use common::live::wait_until;
use common::machines::{browser, with_token};
use common::plugins::{
    CHECK, FakePlugins, INSTALLED, Repo, SKILL, add, core_with_agents_and, ended, found,
    install as put_in_store, jobs, own, refresh, started, store,
};
use common::{Resp, TestCore, sign_in};
use hub_agent::plugins::{Found, Marker};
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
    repo: Repo,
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
            repo,
            market,
        }
    }

    /// The store has the plugin, and nobody told an agent.
    fn put_in_store(&self, plugin: &str) {
        let files = [("skills/a/SKILL.md", SKILL)];
        put_in_store(&self.c, &self.market, plugin, &files);
    }

    /// The Hub's `plugin` as the store holds it is in the agent.
    fn put(&self, agent: usize, plugin: &str, on: bool) {
        let packed = Marker::read(&store(&self.c).join("plugins").join(plugin));
        let there = found(plugin, true, on);
        self.fake.put(KINDS[agent], Found { packed, ..there });
    }

    /// The agent's user turns the Hub's plugin on or off there, or removes it.
    fn change_in_agent(&self, agent: usize, plugin: &str, to: Option<bool>) {
        let kind = KINDS[agent];
        let there = self.fake.plugins(kind).into_iter();
        let was = there.into_iter().find(|p| p.name == plugin && p.ours);
        self.fake.with_only_own(kind, plugin);
        match (was, to) {
            (_, None) => {}
            (Some(was), Some(enabled)) => self.fake.put(kind, Found { enabled, ..was }),
            (None, Some(on)) => self.put(agent, plugin, on),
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

    fn try_again(&self, agent: usize, plugin: &str) -> Option<Value> {
        let path = format!("{INSTALLED}/{plugin}/agents/{}/settle", self.ids[agent]);
        self.ended(&self.post(&path, json!({})))
    }

    fn move_in(&self, agents: &[usize], plugin: &str) -> Option<Value> {
        let ids: Vec<&String> = agents.iter().map(|at| &self.ids[*at]).collect();
        let body = json!({ "marketplace": self.market, "plugin": plugin, "agents": ids });
        self.ended(&self.post("/api/plugins/move", body))
    }

    /// The marketplace has another `jira`.
    fn offer_newer(&self, text: &str) {
        let skill = format!("{SKILL}{text}");
        self.repo.commit(&[("jira/skills/a/SKILL.md", &skill)]);
        let downloaded = refresh(&self.c, &self.cookie, &self.market);
        assert_eq!(self.ended(&downloaded), None);
    }

    /// Waits until no agent is asked any more, and no job runs. Between a look and its job there
    /// is nothing to see, so it has to be quiet for a while.
    fn settled(&self) {
        let mut last = usize::MAX;
        wait_until("the agents to be left alone", || {
            let calls = self.fake.calls().len();
            let is_quiet = std::mem::replace(&mut last, calls) == calls;
            std::thread::sleep(Duration::from_millis(300));
            let jobs = jobs(&self.c, &self.cookie);
            is_quiet && jobs.iter().all(|job| job["state"] == "failed")
        });
    }

    /// Starts the core again, and waits until it is done with the agents.
    fn restart(&mut self) {
        let calls = self.fake.calls().len();
        self.c.restart();
        self.cookie = sign_in(&self.c);
        wait_until("the start to look", || self.fake.calls().len() > calls);
        self.settled();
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

    /// `jira on` for each of the Hub's plugins in the agent.
    fn has(&self, agent: usize) -> Vec<String> {
        let mut plugins = self.fake.plugins(KINDS[agent]);
        plugins.retain(|p| p.ours);
        plugins.sort_by(|a, b| a.name.cmp(&b.name));
        let text = |p: Found| format!("{} {}", p.name, if p.enabled { "on" } else { "off" });
        plugins.into_iter().map(text).collect()
    }

    /// Every call that changed an agent.
    fn changes(&self) -> Vec<String> {
        let mut calls = self.fake.calls();
        calls.retain(|call| !call.ends_with(" list") && !call.contains(" convert "));
        calls
    }

    /// What a failed job leaves, which nobody tries again unasked.
    fn put_failed(&self, agent: usize, plugin: &str, on: bool) {
        let sql = "INSERT INTO plugin_pending (agent_id, plugin, is_on, own, had_ours, error)
                   VALUES (?1, ?2, ?3, NULL, 1, 'no')";
        let row = (&self.ids[agent], plugin, on);
        self.c.db().execute(sql, row).unwrap();
    }
}

#[test]
fn the_first_start_keeps_everything_as_it_is() {
    let mut hub = Hub::new();
    hub.put_in_store("jira");
    hub.put(CLAUDE, "jira", true);
    hub.put(CODEX, "jira", false);
    assert!(hub.set().is_empty());
    hub.restart();
    assert_eq!(hub.set(), ["A jira on", "B jira off", "C jira off"]);
    assert!(hub.changes().is_empty(), "{:?}", hub.changes());
    assert!(jobs(&hub.c, &hub.cookie).is_empty());
    assert_eq!(hub.has(CLAUDE), ["jira on"]);
    assert_eq!(hub.has(CODEX), ["jira off"]);
    assert!(hub.has(AGY).is_empty());
}

#[test]
fn what_is_not_written_down() {
    let hub = Hub::new();
    hub.put_in_store("jira");
    hub.put_in_store("wiki");
    // Not there; still to be changed.
    let held = hub.fake.hold("claude", "install_copy");
    hub.put(CLAUDE, "wiki", true);
    hub.put_failed(CLAUDE, "wiki", false);
    // Nobody can tell.
    hub.fake.fail("codex", "list", "codex cannot be read");
    hub.put(CODEX, "jira", true);
    // Someone else's.
    hub.fake.put("agy", own("Jira", None, "1.0.0", true));
    let r = hub.post(CHECK, json!({}));
    assert_eq!(r.status, 202, "{}", r.body);
    wait_until("claude", || hub.fake.has_waited("claude", "install_copy"));
    assert_eq!(hub.set(), ["C wiki off"]);
    held.add_permits(9);
    hub.settled();
    assert_eq!(hub.set(), ["A jira off", "C wiki off"]);
    assert_eq!(hub.has(CLAUDE), ["jira off", "wiki on"]);
}

#[test]
fn a_change_that_worked_is_kept() {
    let mut hub = Hub::new();
    hub.fake.fail("codex", "turn_on", "codex said no");
    assert!(hub.install("jira").is_some());
    assert_eq!(hub.set(), ["A jira on", "C jira on"]);

    assert_eq!(hub.switch(CLAUDE, "jira", false), None);
    assert_eq!(hub.set(), ["A jira off", "C jira on"]);
    hub.fake.fail("claude", "turn_on", "claude said no");
    assert!(hub.switch(CLAUDE, "jira", true).is_some());
    assert_eq!(hub.set(), ["A jira off", "C jira on"]);
    assert_eq!(hub.switch(AGY, "jira", false), None);
    assert_eq!(hub.set(), ["A jira off", "C jira off"]);

    // What is tried again.
    hub.put_failed(CLAUDE, "jira", true);
    hub.fake.fail("claude", "set_on", "claude said no");
    assert!(hub.try_again(CLAUDE, "jira").is_some());
    assert_eq!(hub.set(), ["A jira off", "C jira off"]);
    hub.fake.mend("claude", "set_on");
    assert_eq!(hub.try_again(CLAUDE, "jira"), None);
    assert_eq!(hub.set(), ["A jira on", "C jira off"]);

    // What is moved, and goes to the others.
    hub.fake
        .put("claude", own("wiki", Some("qa"), "1.0.0", false));
    hub.fake
        .put("codex", own("wiki", Some("qa"), "1.0.0", true));
    hub.fake.fail("codex", "install_copy", "codex said no");
    assert!(hub.move_in(&[CLAUDE, CODEX], "wiki").is_some());
    let set = ["A jira on", "A wiki off", "C jira off", "C wiki on"];
    assert_eq!(hub.set(), set);

    // One that takes too long.
    hub.c.plugin_job_limit = Some(Duration::from_secs(1));
    hub.fake.mend("claude", "turn_on");
    hub.restart();
    let set = hub.set();
    assert!(set.contains(&"A jira on".to_string()), "{set:?}");
    let held = hub.fake.hold("claude", "turn_off");
    let failed = hub.switch(CLAUDE, "jira", false);
    assert_eq!(failed.unwrap()["error"]["code"], "TIMED_OUT");
    assert_eq!(hub.set(), set);
    held.add_permits(9);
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

#[test]
fn an_update_goes_by_the_setting() {
    let hub = Hub::new();
    assert_eq!(hub.install("jira"), None);
    for on in [false, true] {
        for agent in [CLAUDE, CODEX, AGY] {
            assert_eq!(hub.switch(agent, "jira", on), None);
        }
        let set = hub.set();
        let wanted = |agent: usize| match (agent, on) {
            (_, true) => vec!["jira on".to_string()],
            (AGY, false) => vec![],
            (_, false) => vec!["jira off".to_string()],
        };
        let upset = || {
            for agent in [CLAUDE, CODEX] {
                hub.change_in_agent(agent, "jira", Some(!on));
            }
            hub.change_in_agent(AGY, "jira", (!on).then_some(true));
        };

        upset();
        hub.offer_newer(if on { "on" } else { "off" });
        let update = hub.post(&format!("{INSTALLED}/jira/update"), json!({}));
        assert_eq!(hub.ended(&update), None);
        for agent in [CLAUDE, CODEX, AGY] {
            assert_eq!(hub.has(agent), wanted(agent), "{agent} {on}");
        }
        assert_eq!(hub.set(), set);

        upset();
        for agent in [CLAUDE, CODEX, AGY] {
            assert_eq!(hub.try_again(agent, "jira"), None);
            assert_eq!(hub.has(agent), wanted(agent), "{agent} {on}");
        }
        assert_eq!(hub.set(), set);
    }
}
