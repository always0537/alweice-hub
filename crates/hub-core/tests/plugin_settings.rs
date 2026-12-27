//! Which plugins are on is kept in the Hub, and the agents are brought back to it (PRD-64).
//! Marketplaces are Git repositories on this machine and the agents' plugins are in memory
//! (`common::plugins`); no real CLI and no real account is ever touched.

#![cfg(feature = "test-hooks")]

mod common;

use std::time::Duration;

use common::live::wait_until;
use common::machines::{browser, with_token};
use common::plugins::{
    CHECK, FakePlugins, INSTALLED, Repo, SKILL, add, agent, assert_error, core_with_agents_and,
    ended, events, found, install as put_in_store, jobs, own, plugins_dir, read_files, refresh,
    row, sent, started, store, write,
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
                "agents": agents, "removing": null })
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

/// A plugin's files, but for its skill.
type More = &'static [(&'static str, &'static str)];

/// Its extras, or whatever else stops each from being installed.
const CANNOT: [(&str, More, &str); 7] = [
    (
        "with-agents",
        &[("skills/a/SKILL.md", SKILL), ("agents/x.md", "x")],
        "extras",
    ),
    (
        "needs-settings",
        &[("skills/a/SKILL.md", SKILL)],
        "settings",
    ),
    (
        "needs-others",
        &[("skills/a/SKILL.md", SKILL)],
        "dependencies",
    ),
    ("empty", &[("README.md", "x")], "empty"),
    ("npm", &[], "source"),
    ("missing", &[], "unreadable"),
    ("taken", &[("skills/a/SKILL.md", SKILL)], "same_name"),
];

impl Hub {
    fn outside_path(&self, agent: usize) -> String {
        format!("/api/plugins/outside/{}", self.ids[agent])
    }

    /// The agent's own plugins, each with either `move` or `blocked`.
    fn outside(&self, agent: usize) -> Vec<Value> {
        let listed = self.get(&self.outside_path(agent));
        assert_eq!(listed["error"], Value::Null);
        let rows = listed["plugins"].as_array().unwrap().clone();
        for row in &rows {
            assert_ne!(row["move"].is_null(), row["blocked"].is_null(), "{row}");
            let has_extras = row["extras"] != json!([]);
            assert_eq!(has_extras, row["blocked"] == "extras", "{row}");
            assert_eq!(row["project"], false);
        }
        rows
    }

    /// `name: blocked` of each of the agent's own plugins, or `name: move`.
    fn blocked(&self, agent: usize) -> Vec<String> {
        let rows = self.outside(agent).into_iter();
        let text = |row: Value| {
            let why = row["blocked"].as_str().unwrap_or("move").to_string();
            format!("{}: {why}", row["name"].as_str().unwrap())
        };
        rows.map(text).collect()
    }

    /// Adds the marketplace `name`, which offers these plugins; its id.
    fn add_market(&self, name: &str, plugins: Value, files: &[(&str, &str)]) -> String {
        let offered = json!({ "name": name, "plugins": plugins });
        let repo = Repo::market(&self.c, name, &offered, files);
        add(&self.c, &self.cookie, &repo.url())
    }

    /// `more` offers everything in [`CANNOT`].
    fn add_what_cannot(&self) {
        let plugins = CANNOT.map(|(name, ..)| match name {
            "needs-settings" => json!({ "name": name, "source": format!("./{name}"),
                                        "userConfig": { "token": {} } }),
            "needs-others" => json!({ "name": name, "source": format!("./{name}"),
                                      "dependencies": ["other"] }),
            "npm" => json!({ "name": name, "source": { "source": "npm", "package": "x" } }),
            _ => json!({ "name": name, "source": format!("./{name}") }),
        });
        let files = CANNOT.iter().flat_map(|(name, files, _)| {
            files
                .iter()
                .map(move |(path, text)| (format!("{name}/{path}"), *text))
        });
        let files: Vec<(String, &str)> = files.collect();
        let files: Vec<(&str, &str)> = files.iter().map(|(p, t)| (p.as_str(), *t)).collect();
        self.add_market("more", json!(plugins), &files);
        let skill = [("skills/a/SKILL.md", SKILL)];
        put_in_store(&self.c, "01ANOTHER", "taken", &skill);
    }
}

#[test]
fn why_a_copy_cannot_be_moved() {
    let hub = Hub::new();
    hub.add_what_cannot();
    // One that says where its plugins are from, and one that does not.
    for (name, ..) in CANNOT {
        hub.fake
            .put("claude", own(name, Some("more"), "1.0.0", true));
        hub.fake.put("agy", own(name, None, "1.0.0", false));
    }
    let mut cannot: Vec<String> = CANNOT
        .iter()
        .map(|(name, _, why)| format!("{name}: {why}"))
        .collect();
    cannot.sort();
    assert_eq!(hub.blocked(CLAUDE), cannot);
    assert_eq!(hub.blocked(AGY), cannot);
    let rows = hub.outside(CLAUDE);
    let extra = rows.iter().find(|row| row["name"] == "with-agents");
    assert_eq!(
        *extra.unwrap(),
        json!({ "name": "with-agents", "marketplace": "more", "version": "1.0.0", "enabled": true,
                "kind": "own", "project": false, "move": null, "blocked": "extras",
                "extras": ["agents"] })
    );

    for kind in ["claude", "agy"] {
        hub.fake.reset(kind);
    }
    let other_hub = |from: Option<&str>| Found {
        from_other_hub: true,
        ..own("jira", from, "1.0.0", true)
    };
    hub.fake.put("claude", found("left", true, true));
    hub.fake.put("claude", other_hub(Some("alweice-hub-zq81")));
    hub.fake
        .put("claude", own("jira", Some("nobodys"), "1.0.0", true));
    hub.fake
        .put("claude", own("Jira", Some("qa"), "1.0.0", true));
    hub.fake
        .put("claude", own("other", Some("qa"), "1.0.0", true));
    let rows = hub.outside(CLAUDE);
    let texts = rows.iter().map(|row| {
        let text = |key: &str| row[key].as_str().unwrap().to_string();
        [text("name"), text("kind"), text("blocked")].join(" ")
    });
    assert_eq!(
        texts.collect::<Vec<_>>(),
        [
            "jira other_hub other_hub",
            "jira own no_marketplace",
            "Jira own not_offered",
            "left leftover leftover",
            "other own not_offered",
        ]
    );
    hub.fake.put("agy", other_hub(None));
    hub.fake.put("agy", own("Wiki", None, "1.0.0", true));
    assert_eq!(
        hub.blocked(AGY),
        ["jira: other_hub", "Wiki: unknown_source"]
    );

    // Nothing but the agent stands in the way.
    let mcp = r#"{"mcpServers":{"odd":{"command":"x"}}}"#;
    hub.repo.commit(&[("wiki/.mcp.json", mcp)]);
    let downloaded = refresh(&hub.c, &hub.cookie, &hub.market);
    assert_eq!(hub.ended(&downloaded), None);
    for (agent, from) in [(CLAUDE, Some("qa")), (AGY, None)] {
        hub.fake.reset(KINDS[agent]);
        hub.fake.put(KINDS[agent], own("wiki", from, "1.0.0", true));
        assert_eq!(hub.blocked(agent), ["wiki: move"]);
        hub.fake.cannot_use(KINDS[agent], "odd");
        assert_eq!(hub.blocked(agent), ["wiki: cant_use"]);
    }
}

#[test]
fn a_copy_that_can_be_moved() {
    let hub = Hub::new();
    hub.repo
        .commit(&[("jira/.claude-plugin/plugin.json", r#"{"version":"3.0.0"}"#)]);
    let downloaded = refresh(&hub.c, &hub.cookie, &hub.market);
    assert_eq!(hub.ended(&downloaded), None);
    let far = json!([{ "name": "far", "source": { "source": "github", "repo": "owner/far" } }]);
    let elsewhere = hub.add_market("far", far, &[]);
    hub.fake
        .put("claude", own("jira", Some("qa"), "1.0.0", false));
    hub.fake
        .put("claude", own("jira", Some("another"), "0.9.0", true));
    hub.fake
        .put("claude", own("far", Some("far"), "1.0.0", true));
    hub.fake.save_data("claude", "jira", "qa");
    // Nobody asks it, so nobody knows that it has one.
    hub.fake
        .put("codex", own("jira", Some("qa"), "1.0.0", true));
    let rows = hub.outside(CLAUDE);
    let to_move: Vec<&Value> = rows.iter().map(|row| &row["move"]).collect();
    let others = json!([hub.ids[CODEX], hub.ids[AGY]]);
    assert_eq!(
        to_move,
        [
            &json!({ "marketplace": elsewhere, "plugin": "far", "version": null, "unchecked": true,
                     "savedData": false, "unknownSource": false, "alsoHub": false, "stays": null,
                     "others": others }),
            &Value::Null,
            &json!({ "marketplace": hub.market, "plugin": "jira", "version": "3.0.0",
                     "unchecked": false, "savedData": true, "unknownSource": false,
                     "alsoHub": false, "stays": "another", "others": others }),
        ]
    );
    assert_eq!(rows[1]["blocked"], "no_marketplace");

    // As it is sent.
    let post = |to_move: &Value, agent: usize| {
        let body = json!({ "marketplace": to_move["marketplace"], "plugin": to_move["plugin"],
                           "agents": [hub.ids[agent]] });
        hub.ended(&hub.post("/api/plugins/move", body))
    };
    assert_eq!(post(to_move[2], CLAUDE), None);
    assert_eq!(hub.has(CLAUDE), ["jira off"]);
    // The job found it.
    assert!(hub.has(CODEX).is_empty());

    // In the store already.
    let rows = hub.outside(CODEX);
    let there = &rows[0]["move"];
    assert_eq!(there["others"], json!([]));
    assert_eq!(there["alsoHub"], false);
    hub.put(CODEX, "jira", true);
    let rows = hub.outside(CODEX);
    assert_eq!(rows[0]["move"]["alsoHub"], true);
    assert_eq!(post(&rows[0]["move"], CODEX), None);
    assert!(hub.outside(CODEX).is_empty());

    // One that does not say where it is from: the first that can be had, or what the store has.
    hub.add_what_cannot();
    let plugin = |name: &str| json!({ "name": name, "source": format!("./{name}") });
    let files = ["with-agents/skills/a/SKILL.md", "jira/skills/a/SKILL.md"];
    let last = hub.add_market(
        "last",
        json!([plugin("with-agents"), plugin("jira")]),
        &files.map(|path| (path, SKILL)),
    );
    assert_eq!(hub.switch(AGY, "jira", false), None);
    hub.fake.put("agy", own("with-agents", None, "1.0.0", true));
    hub.fake.put("agy", own("jira", None, "1.0.0", true));
    let rows = hub.outside(AGY);
    let from = |row: &Value| row["move"]["marketplace"].clone();
    assert_eq!(from(&rows[0]), hub.market.as_str());
    assert_eq!(from(&rows[1]), last.as_str());
    assert_eq!(rows[1]["move"]["unknownSource"], true);
    assert_eq!(rows[1]["marketplace"], Value::Null);
    assert_eq!(post(&rows[1]["move"], AGY), None);
    assert_eq!(hub.has(AGY), ["with-agents on"]);
}

#[test]
fn asks_one_agent() {
    let hub = Hub::new();
    hub.fake
        .put("codex", own("jira", Some("qa"), "1.0.0", true));
    let held = hub.fake.hold("claude", "list");
    std::thread::scope(|s| {
        let slow = s.spawn(|| hub.outside(CLAUDE));
        wait_until("claude", || hub.fake.has_waited("claude", "list"));
        let calls = hub.fake.calls();
        assert_eq!(hub.blocked(CODEX), ["jira: move"]);
        assert_eq!(hub.fake.calls()[calls.len()..], ["codex list"]);
        held.add_permits(9);
        assert!(slow.join().unwrap().is_empty());
    });
}

#[test]
fn an_agent_that_cannot_be_read() {
    let hub = Hub::new();
    hub.fake
        .put("claude", own("jira", Some("qa"), "1.0.0", true));
    let secret = "claude said no to me@example.com";
    hub.fake.fail("claude", "list", secret);
    let listed = hub.get(&hub.outside_path(CLAUDE));
    let why = listed["error"].as_str().unwrap();
    assert!(why.starts_with("claude said no"), "{why}");
    assert!(!why.contains("me@example.com"), "{why}");
    assert_eq!(listed, json!({ "error": why, "plugins": [] }));

    hub.remove_cli("agy");
    let reason = hub.get(HUB)["agents"][AGY]["reason"].clone();
    assert!(reason.is_string());
    let calls = hub.fake.calls();
    let listed = hub.get(&hub.outside_path(AGY));
    assert_eq!(listed, json!({ "error": reason, "plugins": [] }));
    assert_eq!(hub.fake.calls(), calls);

    let r = browser(
        &hub.c,
        &hub.cookie,
        "GET",
        "/api/plugins/outside/none",
        None,
    );
    assert_error(&r, 404, "NOT_FOUND");
}

#[test]
fn reading_an_agent_keeps_and_puts_back() {
    let hub = Hub::new();
    hub.put_in_store("jira");
    hub.put(CLAUDE, "jira", true);
    let mut socket = events(&hub.c);
    sent(&hub.c, &mut socket);
    assert!(hub.outside(CLAUDE).is_empty());
    assert_eq!(hub.set(), ["A jira on"]);
    let changed = |events: Vec<Value>| {
        let mut events = events;
        events.retain(|event| event["type"] == "plugins.changed");
        events.iter().map(|event| event["data"].clone()).collect()
    };
    let told: Vec<Value> = changed(sent(&hub.c, &mut socket));
    assert_eq!(told, [json!({ "done": true })]);
    // It is known now.
    hub.outside(CLAUDE);
    let told: Vec<Value> = changed(sent(&hub.c, &mut socket));
    assert!(told.is_empty(), "{told:?}");
    assert!(hub.changes().is_empty());

    hub.change_in_agent(CLAUDE, "jira", Some(false));
    hub.outside(CLAUDE);
    wait_until("claude", || hub.has(CLAUDE) == ["jira on"]);
    hub.settled();
    assert_eq!(hub.set()[0], "A jira on");
}

impl Hub {
    /// `jira: why` for each plugin that is marked as one to be removed.
    fn marked(&self) -> Vec<String> {
        let db = self.c.db();
        let sql = "SELECT plugin || ifnull(': ' || error, '') FROM plugin_removals ORDER BY 1";
        let mut rows = db.prepare(sql).unwrap();
        let rows = rows.query_map([], |r| r.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    }

    fn count(&self, table: &str) -> i64 {
        let sql = format!("SELECT count(*) FROM {table}");
        self.c.db().query_row(&sql, [], |r| r.get(0)).unwrap()
    }

    fn is_in_store(&self, plugin: &str) -> bool {
        store(&self.c).join("plugins").join(plugin).exists()
    }
}

#[test]
fn a_removal_that_failed_in_one_agent() {
    let hub = Hub::with(|c| c.plugin_sync = Some(SOON));
    assert_eq!(hub.install("jira"), None);
    let sql = "INSERT INTO project_plugins (agent_id, project_key, plugin, is_on)
               VALUES (?1, 'p', 'jira', 1)";
    hub.c.db().execute(sql, [&hub.ids[CLAUDE]]).unwrap();
    let set = hub.set();
    let before = hub.changes().len();
    hub.fake.fail("codex", "remove", "codex said no");
    assert!(hub.uninstall("JIRA").is_some());
    let removals = ["claude remove jira", "codex remove jira", "agy remove jira"];
    let assert_left_alone = || {
        assert!(hub.has(CLAUDE).is_empty());
        assert_eq!(hub.has(CODEX), ["jira on"]);
        assert!(hub.has(AGY).is_empty());
        assert_eq!(hub.changes()[before..], removals);
        assert_eq!(hub.set(), set);
        assert_eq!(hub.count("plugin_pending"), 0);
        assert_eq!(hub.marked().len(), 1);
    };
    wait_for_looks(&hub, 4);
    assert_left_alone();

    // Whatever else has the agents looked at.
    assert_eq!(hub.post(CHECK, json!({})).status, 202);
    wait_for_looks(&hub, 3);
    assert_left_alone();
    let away = hub.c.home().join(".claude-other");
    std::fs::create_dir(&away).unwrap();
    let new = agent(&hub.c, "claude", "D", Some(&away));
    wait_for_looks(&hub, 3);
    assert_left_alone();
    for agent in [CLAUDE, CODEX, AGY] {
        hub.outside(agent);
    }
    hub.get(&format!("/api/plugins/outside/{new}"));
    wait_for_looks(&hub, 3);
    assert_left_alone();
    // Nor is one that is not as it is set put back.
    hub.change_in_agent(CODEX, "jira", Some(false));
    wait_for_looks(&hub, 3);
    assert_eq!(hub.has(CODEX), ["jira off"]);
    assert_eq!(hub.changes()[before..], removals);

    hub.fake.mend("codex", "remove");
    assert_eq!(hub.uninstall("jira"), None);
    assert!(!hub.is_in_store("jira"));
    for agent in [CLAUDE, CODEX, AGY] {
        assert!(hub.has(agent).is_empty());
    }
    for table in [
        "plugin_removals",
        "plugin_settings",
        "plugin_pending",
        "project_plugins",
    ] {
        assert_eq!(hub.count(table), 0, "{table}");
    }
}

#[test]
fn what_was_seen_before_it_was_removed() {
    // The job has begun, and is about to put it in one agent as the other's turn comes.
    let hub = Hub::new();
    assert_eq!(hub.install("jira"), None);
    for agent in [CLAUDE, CODEX] {
        hub.change_in_agent(agent, "jira", None);
    }
    let held = hub.fake.hold("claude", "install_copy");
    hub.fake.fail("codex", "remove", "codex said no");
    let before = hub.changes().len();
    let r = hub.post(CHECK, json!({}));
    assert_eq!(r.status, 202, "{}", r.body);
    wait_until("claude", || hub.fake.has_waited("claude", "install_copy"));
    let path = format!("{INSTALLED}/jira");
    let removing = browser(&hub.c, &hub.cookie, "DELETE", &path, None);
    assert_eq!(hub.marked(), ["jira"]);
    held.add_permits(9);
    hub.ended(&removing);
    hub.settled();
    let changes = hub.changes().split_off(before);
    let installs = changes.iter().filter(|call| call.contains("install_copy"));
    assert_eq!(installs.count(), 1, "{changes:?}");
    assert!(hub.has(CLAUDE).is_empty());
    assert!(hub.has(CODEX).is_empty());
}

#[test]
fn what_was_left_when_it_is_removed() {
    let mut hub = Hub::new();
    assert_eq!(hub.install("jira"), None);
    // An update that was not finished, and one still to be installed.
    hub.put_failed(CLAUDE, "jira", true);
    hub.change_in_agent(AGY, "jira", None);
    hub.put_failed(AGY, "jira", true);
    let new = "UPDATE plugin_pending SET had_ours = 0, error = NULL WHERE agent_id = ?1";
    hub.c.db().execute(new, [&hub.ids[AGY]]).unwrap();
    // They are gone before the job has changed anything.
    let held = hub.fake.hold("claude", "remove");
    hub.fake.fail("codex", "remove", "codex said no");
    let path = format!("{INSTALLED}/jira");
    let removing = browser(&hub.c, &hub.cookie, "DELETE", &path, None);
    assert_eq!(hub.count("plugin_pending"), 0);
    assert_eq!(hub.marked(), ["jira"]);
    held.add_permits(9);
    assert!(hub.ended(&removing).is_some());
    hub.restart();
    assert!(hub.has(CLAUDE).is_empty());
    assert!(hub.has(AGY).is_empty());

    // A move that took the user's own away stays until that is back.
    let hub = Hub::new();
    hub.fake.put("agy", own("wiki", None, "1.0.0", true));
    let files = hub.fake.files("agy", "wiki");
    hub.fake.break_own("agy", None);
    hub.fake.fail("agy", "install_copy", "agy said no");
    hub.fake.fail("agy", "put_back", "nor this");
    assert!(hub.move_in(&[AGY], "wiki").is_some());
    let backup = plugins_dir(&hub.c, "backup")
        .join(&hub.ids[AGY])
        .join("wiki");
    assert!(hub.uninstall("wiki").is_some());
    assert!(hub.why(AGY, "wiki").is_some());
    assert_eq!(read_files(&backup), files);
    hub.fake.mend("agy", "put_back");
    assert_eq!(hub.uninstall("wiki"), None);
    assert_eq!(hub.fake.plugins("agy"), [own("wiki", None, "1.0.0", true)]);
    assert_eq!(hub.fake.files("agy", "wiki"), files);
    assert!(!backup.exists());
    assert_eq!(hub.count("plugin_pending"), 0);
    assert!(hub.marked().is_empty());
}

impl Hub {
    fn remove(&self, plugin: &str) -> Resp {
        let path = format!("{INSTALLED}/{plugin}");
        browser(&self.c, &self.cookie, "DELETE", &path, None)
    }

    /// `jira` was installed everywhere, and is still in Codex after its user removed it.
    fn with_one_left(configure: impl FnOnce(&mut TestCore)) -> Hub {
        let hub = Hub::with(configure);
        assert_eq!(hub.install("jira"), None);
        hub.fake.fail("codex", "remove", "codex said no");
        assert!(hub.uninstall("jira").is_some());
        hub
    }

    /// How often it was tried to remove `jira` from the agent.
    fn removals(&self, agent: usize) -> usize {
        let call = format!("{} remove jira", KINDS[agent]);
        self.changes()
            .iter()
            .filter(|there| **there == call)
            .count()
    }

    fn removing(&self, plugin: &str) -> Value {
        row(&self.get(HUB), plugin)["removing"].clone()
    }
}

#[test]
fn a_start_goes_on_removing() {
    let mut hub = Hub::with_one_left(|_| {});
    assert_eq!(hub.marked(), ["jira: B: codex said no"]);
    let tries = hub.removals(CODEX);
    hub.fake.fail("codex", "remove", "codex still says no");
    hub.restart();
    assert_eq!(hub.marked(), ["jira: B: codex still says no"]);
    assert_eq!(hub.removals(CODEX), tries + 1);
    assert!(hub.has(CLAUDE).is_empty());
    assert_eq!(hub.has(CODEX), ["jira on"]);
    hub.fake.mend("codex", "remove");
    hub.restart();
    assert!(!hub.is_in_store("jira"));
    assert!(hub.has(CODEX).is_empty());
    assert!(hub.marked().is_empty());
    assert!(hub.set().is_empty());

    // It had left the store when the core stopped.
    let sql = "INSERT INTO plugin_removals (plugin, error) VALUES ('Jira', 'no'), ('other', NULL)";
    hub.c.db().execute(sql, []).unwrap();
    let before = hub.fake.calls();
    hub.c.restart();
    hub.cookie = sign_in(&hub.c);
    assert!(hub.marked().is_empty());
    assert_eq!(hub.fake.calls(), before);
    assert!(jobs(&hub.c, &hub.cookie).is_empty());
}

/// The users' own are halfway to the Hub, beside it or with a backup, when the core stops before the
/// removal has come to them.
#[test]
fn a_start_goes_on_removing_but_not_the_own_copies() {
    let mut hub = Hub::new();
    hub.put_in_store("jira");
    hub.put(CLAUDE, "jira", true);
    let of_codex = own("jira", Some("qa"), "1.0.0", true);
    let of_agy = own("jira", None, "1.0.0", true);
    hub.fake.put("codex", of_codex.clone());
    hub.fake.put("agy", of_agy.clone());
    let files = hub.fake.files("agy", "jira");
    let backup = plugins_dir(&hub.c, "backup")
        .join(&hub.ids[AGY])
        .join("jira");
    for (rel, text) in &files {
        write(&backup, rel, text);
    }
    for (agent, from) in [(CODEX, "qa"), (AGY, "")] {
        let sql = "INSERT INTO plugin_pending (agent_id, plugin, is_on, own, had_ours, error)
                   VALUES (?1, 'jira', 1, ?2, 0, NULL)";
        hub.c.db().execute(sql, (&hub.ids[agent], from)).unwrap();
    }
    let held = hub.fake.hold("claude", "remove");
    started(&hub.remove("jira"));
    wait_until("claude", || hub.fake.has_waited("claude", "remove"));
    hub.c.stop();
    assert_eq!(hub.marked(), ["jira"]);
    assert_eq!(hub.count("plugin_pending"), 2);
    held.add_permits(9);

    hub.restart();
    let left = ["codex", "agy"].map(|kind| hub.fake.plugins(kind));
    assert_eq!(left, [[of_codex], [of_agy]]);
    assert_eq!(hub.fake.files("agy", "jira"), files);
    assert!(hub.has(CLAUDE).is_empty());
    assert!(!hub.is_in_store("jira"));
    assert!(!backup.exists());
    assert!(hub.marked().is_empty());
    assert_eq!(hub.count("plugin_pending"), 0);
    let changes = hub.changes();
    let is_install = |call: &&String| call.contains("install_copy");
    assert_eq!(changes.iter().filter(is_install).count(), 0, "{changes:?}");
}

#[test]
fn a_removal_that_took_too_long() {
    let hub = Hub::with(|c| {
        c.plugin_sync = Some(SOON);
        c.plugin_job_limit = Some(Duration::from_secs(3));
    });
    assert_eq!(hub.install("jira"), None);
    let before = hub.changes().len();
    let held = hub.fake.hold("codex", "remove");
    let failed = hub.uninstall("jira").unwrap();
    assert_eq!(failed["error"]["code"], "TIMED_OUT");
    assert_eq!(hub.marked(), ["jira: This took too long."]);
    wait_for_looks(&hub, 4);
    assert!(hub.has(CLAUDE).is_empty());
    assert_eq!(hub.has(CODEX), ["jira on"]);
    assert_eq!(
        hub.changes()[before..],
        ["claude remove jira", "codex remove jira"]
    );
    held.add_permits(9);
}

#[test]
fn nothing_else_changes_one_that_is_going() {
    let hub = Hub::new();
    assert_eq!(hub.install("jira"), None);
    hub.offer_newer("newer");
    hub.fake
        .put("claude", own("jira", Some("qa"), "1.0.0", true));
    let requests = || {
        let update = format!("{INSTALLED}/jira/update");
        let settle = format!("{INSTALLED}/jira/agents/{}/settle", hub.ids[CODEX]);
        let to_move = json!({ "marketplace": hub.market, "plugin": "jira",
                              "agents": [hub.ids[CLAUDE]] });
        [
            hub.press(CLAUDE, "jira", false),
            hub.press(AGY, "jira", true),
            hub.post(&update, json!({})),
            hub.post(&settle, json!({})),
            hub.post("/api/plugins/move", to_move),
        ]
    };

    // They wait for another job, and the plugin is removed meanwhile.
    let held = hub.fake.hold("claude", "turn_on");
    let body = json!({ "marketplace": hub.market, "plugin": "wiki" });
    let other = hub.post(INSTALLED, body);
    wait_until("claude", || hub.fake.has_waited("claude", "turn_on"));
    let waiting = requests().map(|r| started(&r));
    hub.fake.fail("codex", "remove", "codex said no");
    let set = hub.set();
    let before = hub.changes().len();
    let marker = Marker::read(&store(&hub.c).join("plugins/jira"));
    let removing = hub.remove("jira");
    held.add_permits(9);
    assert_eq!(hub.ended(&other), None);
    assert!(hub.ended(&removing).is_some());
    let refused = json!({ "code": "PLUGIN_REMOVING", "message": "This plugin is being removed." });
    for id in waiting {
        let failed = ended(&hub.c, &hub.cookie, &id).unwrap();
        assert_eq!(failed["error"], refused);
    }

    let of_jobs = jobs(&hub.c, &hub.cookie);
    for r in requests() {
        assert_error(&r, 409, "PLUGIN_REMOVING");
        assert_eq!(r.json()["error"]["message"], refused["message"]);
    }
    assert_eq!(jobs(&hub.c, &hub.cookie), of_jobs);
    let changes = hub.changes().split_off(before);
    let of_jira: Vec<&String> = changes.iter().filter(|c| c.contains("jira")).collect();
    let removals = ["claude remove jira", "codex remove jira", "agy remove jira"];
    assert_eq!(of_jira, removals);
    let of_it = |set: Vec<String>| set.into_iter().filter(|row| row.contains("jira"));
    assert!(of_it(hub.set()).eq(of_it(set)));
    assert_eq!(hub.count("plugin_pending"), 0);
    assert_eq!(Marker::read(&store(&hub.c).join("plugins/jira")), marker);
}

#[test]
fn installing_it_again_keeps_it() {
    let hub = Hub::with_one_left(|_| {});
    let marker = Marker::read(&store(&hub.c).join("plugins/jira"));
    let plugin = |name: &str| json!({ "name": name, "source": format!("./{name}") });
    let files = [("jira/skills/a/SKILL.md", SKILL)];
    let other = hub.add_market("other", json!([plugin("jira")]), &files);
    let press = |market: &str| {
        let body = json!({ "marketplace": market, "plugin": "jira" });
        hub.post(INSTALLED, body)
    };
    assert_error(&press(&other), 409, "SAME_NAME");
    assert_eq!(hub.marked(), ["jira: B: codex said no"]);

    // A job is about to remove it, or waits to.
    let held = hub.fake.hold("codex", "remove");
    let again = hub.remove("jira");
    wait_until("codex", || hub.fake.has_waited("codex", "remove"));
    assert_error(&press(&hub.market), 409, "ALREADY_INSTALLED");
    assert_error(&press(&other), 409, "SAME_NAME");
    assert_eq!(hub.marked(), ["jira"]);
    held.add_permits(9);
    assert!(hub.ended(&again).is_some());
    let held = hub.fake.hold("claude", "turn_on");
    let body = json!({ "marketplace": hub.market, "plugin": "wiki" });
    let before_it = hub.post(INSTALLED, body);
    wait_until("claude", || hub.fake.has_waited("claude", "turn_on"));
    let waiting = hub.remove("jira");
    assert_error(&press(&hub.market), 409, "ALREADY_INSTALLED");
    assert_eq!(hub.marked(), ["jira"]);
    held.add_permits(9);
    assert_eq!(hub.ended(&before_it), None);
    assert!(hub.ended(&waiting).is_some());

    // One is set to be off, one has no setting, and one will say no.
    hub.fake.fail("agy", "install_copy", "agy said no");
    hub.put_setting(CODEX, "jira", false);
    let sql = "DELETE FROM plugin_settings WHERE agent_id = ?1";
    hub.c.db().execute(sql, [&hub.ids[CLAUDE]]).unwrap();
    // The marketplace does not offer it any more, and cannot be downloaded.
    let left = json!({ "name": "qa", "plugins": [plugin("wiki")] });
    hub.repo.offer(&left);
    assert_eq!(hub.ended(&refresh(&hub.c, &hub.cookie, &hub.market)), None);
    std::fs::rename(&hub.repo.dir, hub.repo.dir.with_file_name("away")).unwrap();
    let before = hub.changes().len();
    let job = press(&hub.market);
    let id = started(&job);
    assert!(hub.marked().is_empty());
    let failed = hub.ended(&job).unwrap();
    assert_eq!(failed["kind"], "settle");
    assert_eq!(failed["failures"][0]["message"], "agy said no");
    // Why it could not be removed is old.
    let left = jobs(&hub.c, &hub.cookie);
    assert_eq!(left.len(), 1, "{left:?}");
    assert_eq!(left[0]["id"], id.as_str());
    let set = hub.set();
    let of_jira: Vec<&String> = set.iter().filter(|row| row.contains("jira")).collect();
    assert_eq!(of_jira, ["A jira on", "B jira on", "C jira on"]);
    assert_eq!(hub.has(CLAUDE), ["jira on", "wiki on"]);
    assert_eq!(hub.has(CODEX), ["jira on", "wiki on"]);
    assert_eq!(hub.why(AGY, "jira"), Some("agy said no".into()));
    assert_eq!(Marker::read(&store(&hub.c).join("plugins/jira")), marker);
    let changes = hub.changes().split_off(before);
    assert!(!changes.iter().any(|c| c.contains("remove")), "{changes:?}");
    hub.fake.mend("agy", "install_copy");
    assert_eq!(hub.try_again(AGY, "jira"), None);
    assert_error(&press(&hub.market), 404, "NOT_FOUND");
}

#[test]
fn an_agent_that_cannot_use_it_stays_without_it() {
    let hub = Hub::new();
    let mcp = r#"{"mcpServers":{"odd":{"command":"x"}}}"#;
    hub.repo.commit(&[("jira/.mcp.json", mcp)]);
    assert_eq!(hub.ended(&refresh(&hub.c, &hub.cookie, &hub.market)), None);
    hub.fake.cannot_use("claude", "odd");
    assert_eq!(hub.install("jira"), None);
    hub.fake.fail("codex", "remove", "codex said no");
    assert!(hub.uninstall("jira").is_some());
    assert_eq!(hub.install("jira"), None);
    assert_eq!(hub.set(), ["B jira on", "C jira on"]);
    assert!(hub.has(CLAUDE).is_empty());
    assert_eq!(hub.has(AGY), ["jira on"]);
}

#[test]
fn the_list_says_what_is_being_removed() {
    let hub = Hub::new();
    assert_eq!(hub.install("jira"), None);
    assert_eq!(hub.removing("jira"), Value::Null);
    hub.fake.fail("codex", "remove", "codex said no");
    assert!(hub.uninstall("jira").is_some());
    let states = hub.states("jira");
    assert_eq!(hub.removing("jira"), json!({ "error": "B: codex said no" }));
    assert_eq!(hub.removing("wiki"), Value::Null);
    assert_eq!(states, ["on"; 3]);

    // One that is being tried again has no reason yet, whatever is written.
    hub.fake.fail("agy", "remove", "nor me@example.com");
    let held = hub.fake.hold("codex", "remove");
    let again = hub.remove("jira");
    wait_until("codex", || hub.fake.has_waited("codex", "remove"));
    assert_eq!(hub.removing("jira"), json!({ "error": null }));
    let old = "UPDATE plugin_removals SET error = 'old'";
    hub.c.db().execute(old, []).unwrap();
    assert_eq!(hub.removing("jira"), json!({ "error": null }));
    held.add_permits(9);
    assert!(hub.ended(&again).is_some());
    assert_eq!(hub.removing("jira"), json!({ "error": "B: codex said no" }));
    // Marked, and no job yet.
    let untried = "UPDATE plugin_removals SET error = NULL";
    hub.c.db().execute(untried, []).unwrap();
    assert_eq!(hub.removing("jira"), json!({ "error": null }));
}

#[test]
fn a_copy_of_one_that_is_not_offered_any_more() {
    let not_listed = |hub: &Hub| {
        let plugin = json!({ "name": "wiki", "source": "./wiki" });
        hub.repo
            .offer(&json!({ "name": "qa", "plugins": [plugin] }));
        let downloaded = refresh(&hub.c, &hub.cookie, &hub.market);
        assert_eq!(hub.ended(&downloaded), None);
    };
    let not_read = |hub: &Hub| {
        let folder = plugins_dir(&hub.c, "marketplaces").join(&hub.market);
        std::fs::remove_file(folder.join(".claude-plugin/marketplace.json")).unwrap();
        assert!(hub.get(HUB)["marketplaces"][0]["error"].is_string());
    };
    let ways: [&dyn Fn(&Hub); 2] = [&not_listed, &not_read];
    for lose in ways {
        let hub = Hub::new();
        hub.put_in_store("jira");
        lose(&hub);
        for (agent, from) in [(CLAUDE, Some("qa")), (AGY, None)] {
            let kind = KINDS[agent];
            // Another name to the store.
            hub.fake.put(kind, own("Jira", from, "1.0.0", true));
            let why = if agent == AGY {
                "unknown_source"
            } else {
                "not_offered"
            };
            assert_eq!(hub.blocked(agent), [format!("Jira: {why}")]);
            hub.fake.reset(kind);

            hub.fake.put(kind, own("jira", from, "1.0.0", true));
            let rows = hub.outside(agent);
            let to_move = &rows[0]["move"];
            assert_eq!(to_move["marketplace"], hub.market.as_str(), "{}", rows[0]);
            assert_eq!(to_move["others"], json!([]));
            assert_eq!(hub.move_in(&[agent], "jira"), None);
            assert_eq!(hub.has(agent), ["jira on"]);
            assert!(hub.outside(agent).is_empty());
        }
    }
}
