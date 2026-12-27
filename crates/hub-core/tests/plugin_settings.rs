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
    install as put_in_store, jobs, own, refresh, row, started, store,
};
use common::{Resp, TestCore, sign_in};
use hub_agent::plugins::{Found, Marker, Stamp};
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

    /// Asks for a check, and waits until it is done with the agents.
    fn check(&self) {
        let calls = self.fake.calls().len();
        let r = self.post(CHECK, json!({}));
        assert_eq!(r.status, 202, "{}", r.body);
        wait_until("a look", || self.fake.calls().len() > calls);
        self.settled();
    }

    /// The reason kept for the plugin in the agent; `None` when nothing is left to do.
    fn why(&self, agent: usize, plugin: &str) -> Option<String> {
        let sql =
            "SELECT ifnull(error, '') FROM plugin_pending WHERE agent_id = ?1 AND plugin = ?2";
        let db = self.c.db();
        db.query_row(sql, (&self.ids[agent], plugin), |r| r.get(0))
            .ok()
    }

    /// How often the agent was asked for its plugins.
    fn asked(&self, agent: usize) -> usize {
        let list = format!("{} list", KINDS[agent]);
        self.fake
            .calls()
            .iter()
            .filter(|call| **call == list)
            .count()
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

/// How often a test's core looks at the agents, when that is what the test is about.
const SOON: Duration = Duration::from_millis(200);

/// Lets the core look at the agents `times` times more, by what `agy` is asked.
fn wait_for_looks(hub: &Hub, times: usize) {
    let looks = hub.asked(AGY);
    wait_until("some looks", || hub.asked(AGY) >= looks + times);
}

#[test]
fn a_start_puts_it_back() {
    let mut hub = Hub::new();
    assert_eq!(hub.install("jira"), None);
    assert_eq!(hub.install("wiki"), None);
    for agent in [CLAUDE, CODEX, AGY] {
        assert_eq!(hub.switch(agent, "wiki", false), None);
    }
    let set = hub.set();
    for agent in [CLAUDE, CODEX] {
        hub.change_in_agent(agent, "jira", Some(false));
        hub.change_in_agent(agent, "wiki", Some(true));
    }
    hub.change_in_agent(AGY, "wiki", Some(true));
    hub.restart();
    for agent in [CLAUDE, CODEX] {
        assert_eq!(hub.has(agent), ["jira on", "wiki off"], "{agent}");
    }
    assert_eq!(hub.has(AGY), ["jira on"]);
    assert_eq!(hub.set(), set);
    assert!(jobs(&hub.c, &hub.cookie).is_empty());
}

#[test]
fn it_is_put_back_while_the_hub_runs() {
    let hub = Hub::with(|c| c.plugin_sync = Some(SOON));
    assert_eq!(hub.install("jira"), None);
    assert_eq!(hub.switch(CODEX, "jira", false), None);
    let set = hub.set();
    hub.change_in_agent(CLAUDE, "jira", Some(false));
    hub.change_in_agent(CODEX, "jira", Some(true));
    // No request is made meanwhile.
    wait_until("both", || {
        hub.has(CLAUDE) == ["jira on"] && hub.has(CODEX) == ["jira off"]
    });
    assert_eq!(hub.set(), set);
}

#[test]
fn one_that_was_removed_comes_back() {
    let hub = Hub::new();
    assert_eq!(hub.install("jira"), None);
    assert_eq!(hub.install("wiki"), None);
    for agent in [CLAUDE, CODEX, AGY] {
        assert_eq!(hub.switch(agent, "wiki", false), None);
        for plugin in ["jira", "wiki"] {
            hub.change_in_agent(agent, plugin, None);
        }
    }
    let set = hub.set();
    hub.check();
    for agent in [CLAUDE, CODEX] {
        assert_eq!(hub.has(agent), ["jira on", "wiki off"], "{agent}");
    }
    assert_eq!(hub.has(AGY), ["jira on"]);
    assert_eq!(hub.set(), set);
}

#[test]
fn an_old_copy_is_replaced() {
    let hub = Hub::new();
    hub.put_in_store("jira");
    hub.put_in_store("wiki");
    // Nobody knows how the first is to be; the other is not as it is set, too.
    let old = |plugin: &str, on: bool| found(plugin, true, on);
    hub.fake.put("codex", old("jira", false));
    hub.fake.put("codex", old("wiki", false));
    hub.fake.put("agy", old("jira", true));
    hub.put_setting(CODEX, "wiki", true);
    // It has none of its own.
    hub.fake.put("claude", old("jira", true));
    hub.put_setting(CLAUDE, "wiki", false);
    hub.put(CLAUDE, "wiki", false);
    hub.check();
    assert_eq!(hub.has(CODEX), ["jira off", "wiki on"]);
    assert_eq!(hub.has(AGY), ["jira on"]);
    for kind in ["codex", "agy"] {
        for copy in hub.fake.plugins(kind) {
            let packed = Marker::read(&store(&hub.c).join("plugins").join(&copy.name));
            assert!(packed.is_some());
            assert_eq!(copy.packed, packed, "{kind} {}", copy.name);
        }
    }
    let changes = hub.changes();
    let of_claude = changes.iter().filter(|call| call.starts_with("claude"));
    assert_eq!(of_claude.count(), 0, "{changes:?}");
}

#[test]
fn others_are_left_alone() {
    let mut hub = Hub::new();
    for plugin in ["jira", "wiki", "both"] {
        hub.put_in_store(plugin);
        for agent in [CLAUDE, CODEX, AGY] {
            hub.put_setting(agent, plugin, true);
        }
    }
    let other_hub = Found {
        from_other_hub: true,
        ..own("wiki", Some("alweice-hub-zq81"), "1.0.0", false)
    };
    let beside = own("both", Some("qa"), "1.0.0", false);
    hub.fake
        .put("claude", own("jira", Some("qa"), "1.0.0", false));
    hub.fake.put("claude", other_hub);
    hub.fake.put("claude", beside.clone());
    hub.put(CLAUDE, "both", false);
    hub.fake.fail("codex", "list", "codex cannot be read");
    hub.put(CODEX, "jira", false);
    // Its CLI is gone.
    hub.remove_cli("agy");
    let before = KINDS.map(|kind| hub.fake.plugins(kind));
    hub.restart();
    // The Hub's own goes by what is set, whatever is beside it.
    assert_eq!(hub.changes(), ["claude set_on both true"]);
    let [mut claude, codex, agy] = before;
    claude.last_mut().unwrap().enabled = true;
    assert_eq!(hub.fake.plugins("claude"), claude);
    assert!(claude.contains(&beside));
    assert_eq!(hub.fake.plugins("codex"), codex);
    assert_eq!(hub.fake.plugins("agy"), agy);
}

#[test]
fn one_that_cannot_be_put_back_waits() {
    let hub = Hub::with(|c| c.plugin_sync = Some(SOON));
    assert_eq!(hub.install("jira"), None);
    hub.fake.fail("claude", "set_on", "claude said no");
    hub.change_in_agent(CLAUDE, "jira", Some(false));
    wait_until("a try", || {
        hub.why(CLAUDE, "jira") == Some("claude said no".into())
    });
    let tries = || {
        let changes = hub.changes();
        changes
            .iter()
            .filter(|call| call.contains("set_on"))
            .count()
    };
    let before = tries();
    wait_for_looks(&hub, 4);
    assert_eq!(tries(), before);
    assert_eq!(hub.why(CLAUDE, "jira"), Some("claude said no".into()));
    assert!(hub.set().contains(&"A jira on".to_string()));

    hub.fake.mend("claude", "set_on");
    assert_eq!(hub.try_again(CLAUDE, "jira"), None);
    assert_eq!(hub.has(CLAUDE), ["jira on"]);
    assert_eq!(hub.why(CLAUDE, "jira"), None);
}

#[test]
fn asks_only_when_something_changed() {
    let hub = Hub::with(|c| c.plugin_sync = Some(SOON));
    let file = hub.c.dir.path().join("stamp");
    let stamp = |text: &str| {
        std::fs::write(&file, text).unwrap();
        Stamp::of(std::slice::from_ref(&file)).unwrap()
    };
    hub.fake.set_stamp("claude", stamp("1"));
    hub.fake.set_stamp("codex", stamp("1"));
    assert_eq!(hub.install("jira"), None);
    // One look may have begun before the job had ended.
    wait_for_looks(&hub, 3);
    let asked = [hub.asked(CLAUDE), hub.asked(CODEX)];
    wait_for_looks(&hub, 4);
    assert_eq!([hub.asked(CLAUDE), hub.asked(CODEX)], asked);

    hub.change_in_agent(CLAUDE, "jira", Some(false));
    hub.fake.set_stamp("claude", stamp("22"));
    wait_until("claude", || hub.has(CLAUDE) == ["jira on"]);
    // One that cannot be read is asked again and again.
    hub.fake.fail("codex", "list", "codex cannot be read");
    hub.fake.set_stamp("codex", stamp("333"));
    let asked = hub.asked(CODEX);
    wait_until("codex", || hub.asked(CODEX) >= asked + 3);
}

#[test]
fn a_press_is_not_undone() {
    let hub = Hub::with(|c| c.plugin_sync = Some(SOON));
    assert_eq!(hub.install("jira"), None);
    let held = hub.fake.hold("claude", "turn_off");
    let pressed = hub.press(CLAUDE, "jira", false);
    wait_until("the press", || hub.fake.has_waited("claude", "turn_off"));
    wait_for_looks(&hub, 3);
    held.add_permits(9);
    assert_eq!(hub.ended(&pressed), None);
    wait_for_looks(&hub, 3);
    assert_eq!(hub.has(CLAUDE), ["jira off"]);
    assert!(hub.set().contains(&"A jira off".to_string()));

    // Pressed while it is being put back.
    let held = hub.fake.hold("claude", "set_on");
    hub.change_in_agent(CLAUDE, "jira", Some(true));
    wait_until("the job", || hub.fake.has_waited("claude", "set_on"));
    let pressed = hub.press(CLAUDE, "jira", true);
    held.add_permits(99);
    assert_eq!(hub.ended(&pressed), None);
    wait_for_looks(&hub, 3);
    assert_eq!(hub.has(CLAUDE), ["jira on"]);
    assert!(hub.set().contains(&"A jira on".to_string()));
}

const HUB: &str = "/api/plugins/hub";

impl Hub {
    fn get(&self, path: &str) -> Value {
        let r = browser(&self.c, &self.cookie, "GET", path, None);
        assert_eq!(r.status, 200, "{}", r.body);
        r.json()
    }

    /// `on` for each agent, as the Hub's list has the plugin; `on: why` when it is still to be
    /// done.
    fn states(&self, plugin: &str) -> Vec<String> {
        let row = row(&self.get(HUB), plugin);
        let agents = row["agents"].as_array().unwrap().iter().zip(&self.ids);
        let text = |(agent, id): (&Value, &String)| {
            assert_eq!(agent["id"], id.as_str());
            let state = agent["state"].as_str().unwrap();
            match &agent["pending"] {
                Value::Null => state.to_string(),
                pending => format!("{state}: {}", pending["error"]),
            }
        };
        agents.map(text).collect()
    }

    fn remove_cli(&self, kind: &str) {
        for entry in std::fs::read_dir(self.c.bin()).unwrap() {
            let path = entry.unwrap().path();
            if path.file_stem().unwrap() == kind {
                std::fs::remove_file(path).unwrap();
            }
        }
    }
}

#[test]
fn the_hubs_own_list_waits_for_no_agent() {
    let mut hub = Hub::new();
    assert_eq!(hub.install("jira"), None);
    assert_eq!(hub.switch(CODEX, "jira", false), None);
    let held = KINDS.map(|kind| hub.fake.hold(kind, "list"));
    hub.c.restart();
    hub.cookie = sign_in(&hub.c);
    wait_until("the start to ask", || {
        KINDS.iter().all(|kind| hub.fake.has_waited(kind, "list"))
    });
    let calls = hub.fake.calls();
    assert_eq!(hub.states("jira"), ["on", "off", "on"]);
    let listed = hub.get(HUB);
    assert_eq!(listed["marketplaces"][0]["name"], "qa");
    assert_eq!(row(&listed, "jira")["installed"], true);
    assert_eq!(row(&listed, "wiki")["install"], "yes");
    assert_eq!(hub.fake.calls(), calls);
    held.iter().for_each(|permits| permits.add_permits(99));
}

#[test]
fn the_state_by_the_setting() {
    let hub = Hub::new();
    assert_eq!(hub.install("jira"), None);
    hub.put_setting(AGY, "JIRA", false);
    assert_eq!(hub.states("jira"), ["on", "on", "off"]);
    // Not installed.
    assert_eq!(hub.states("wiki"), ["unknown"; 3]);

    // What is still to be done goes before what is set.
    hub.put_failed(CODEX, "jira", false);
    assert_eq!(hub.states("jira"), ["on", "off: \"no\"", "off"]);
    let untried = "UPDATE plugin_pending SET error = NULL";
    hub.c.db().execute(untried, []).unwrap();
    assert_eq!(hub.states("jira"), ["on", "off: null", "off"]);
    let held = hub.fake.hold("codex", "set_on");
    let path = format!("{INSTALLED}/jira/agents/{}/settle", hub.ids[CODEX]);
    let job = hub.post(&path, json!({}));
    wait_until("the job", || hub.fake.has_waited("codex", "set_on"));
    assert_eq!(hub.states("jira"), ["on", "off", "off"]);
    held.add_permits(9);
    assert_eq!(hub.ended(&job), None);
    assert_eq!(hub.states("jira"), ["on", "off", "off"]);

    // One the agent cannot use, installed or not.
    let mcp = r#"{"mcpServers":{"odd":{"command":"x"}}}"#;
    let files = [("skills/a/SKILL.md", SKILL), (".mcp.json", mcp)];
    put_in_store(&hub.c, &hub.market, "odd", &files);
    hub.fake.cannot_use("claude", "odd");
    hub.put_setting(CLAUDE, "odd", true);
    hub.put_setting(AGY, "odd", true);
    assert_eq!(hub.states("odd"), ["cant_use", "unknown", "on"]);
    hub.repo.commit(&[("wiki/.mcp.json", mcp)]);
    let downloaded = refresh(&hub.c, &hub.cookie, &hub.market);
    assert_eq!(hub.ended(&downloaded), None);
    assert_eq!(hub.states("wiki"), ["cant_use", "unknown", "unknown"]);

    hub.remove_cli("claude");
    for plugin in ["jira", "odd", "wiki"] {
        assert_eq!(hub.states(plugin)[CLAUDE], "unavailable");
    }
}

#[test]
fn the_whole_answer() {
    let hub = Hub::new();
    assert_eq!(hub.install("jira"), None);
    hub.put_failed(CLAUDE, "jira", true);
    hub.remove_cli("agy");
    hub.fake
        .put("claude", own("jenkins", Some("qa"), "1.0.0", true));
    let shown = with_token(&hub.c, "GET", "/api/agents", None).json();
    let hint = shown["agents"][AGY]["hint"].clone();
    assert!(hint.is_string());
    let agent = |at: usize, name: &str, kind_name: &str, reason: Value| {
        json!({ "id": hub.ids[at], "name": name, "kind": KINDS[at], "kindName": kind_name,
                "available": reason.is_null(), "reason": reason })
    };
    let state = |at: usize, state: &str, pending: Value| json!({ "id": hub.ids[at], "state": state, "pending": pending });
    let plugin = |name: &str, installed: bool, agents: Value| {
        json!({ "marketplace": hub.market, "name": name, "description": null, "version": null,
                "skills": 1, "mcpServers": 0, "claudeOnlyText": false, "install": "yes",
                "extras": [], "installed": installed, "update": null, "updateError": null,
                "agents": agents })
    };
    let mut listed = hub.get(HUB);
    // As the other list has it, whatever a plugin without a version is said to be.
    let other = hub.get("/api/plugins");
    for (at, row) in listed["plugins"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .enumerate()
    {
        assert_eq!(row["version"], other["plugins"][at]["version"]);
        row["version"] = Value::Null;
    }
    assert_eq!(
        listed,
        json!({
            "git": true,
            "agents": [
                agent(CLAUDE, "A", "Claude Code", Value::Null),
                agent(CODEX, "B", "Codex", Value::Null),
                agent(AGY, "C", shown["agents"][AGY]["kindName"].as_str().unwrap(), hint),
            ],
            "marketplaces": [{ "id": hub.market, "name": "qa", "url": hub.repo.url(),
                               "refreshedAt": "2027-01-15T08:00:00Z", "error": null }],
            "plugins": [
                plugin("jira", true, json!([
                    state(CLAUDE, "on", json!({ "error": "no" })),
                    state(CODEX, "on", Value::Null),
                    state(AGY, "unavailable", Value::Null),
                ])),
                plugin("wiki", false, json!([
                    state(CLAUDE, "unknown", Value::Null),
                    state(CODEX, "unknown", Value::Null),
                    state(AGY, "unavailable", Value::Null),
                ])),
            ],
            "jobs": [],
            "checks": [],
        })
    );
}
