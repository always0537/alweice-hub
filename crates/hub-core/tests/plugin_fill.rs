//! Every agent gets the plugins the Hub has installed, turned off (PRD-63). The agents' plugins
//! are in memory (`common::plugins`); no real CLI and no real account is ever touched.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::time::Duration;

use common::live::wait_until;
use common::machines::browser;
use common::plugins::{
    CHECK, FakePlugins, INSTALLED, SKILL, agent, core_with_agents, default_dir, ended, found,
    install as put_in_store, jobs, list, own, row, started, states, store,
};
use common::{TestCore, sign_in};
use hub_agent::plugins::{Found, Marker};
use hub_platform::testing::write_fake_cli;
use serde_json::{Value, json};

const MCP: &str = r#"{"mcpServers":{"odd":{"command":"x"}}}"#;

struct Hub {
    c: TestCore,
    cookie: String,
    fake: FakePlugins,
    ids: Vec<String>,
}

impl Hub {
    /// An agent of each of `kinds`, `A` and on, and nothing in the store.
    fn new(kinds: &[&str]) -> Hub {
        let (c, cookie, fake, ids) = core_with_agents(kinds);
        fake.turn_on_copies("codex");
        fake.have_one_per_name("agy");
        Hub {
            c,
            cookie,
            fake,
            ids,
        }
    }

    fn put_in_store(&self, plugin: &str) {
        let files = [("skills/a/SKILL.md", SKILL)];
        put_in_store(&self.c, "01GONE", plugin, &files);
    }

    /// The Hub's `plugin` as the store holds it is in `kind`.
    fn put(&self, kind: &str, plugin: &str, on: bool) {
        let packed = Marker::read(&store(&self.c).join("plugins").join(plugin));
        let there = found(plugin, true, on);
        self.fake.put(kind, Found { packed, ..there });
    }

    /// Asks for a check, and waits until it is done with the agents.
    fn check(&self) {
        let calls = self.fake.calls().len();
        self.ask_to_check();
        wait_until("a look", || self.fake.calls().len() > calls);
        self.settled();
    }

    fn ask_to_check(&self) {
        let r = browser(&self.c, &self.cookie, "POST", CHECK, Some("{}"));
        assert_eq!(r.status, 202, "{}", r.body);
    }

    /// Waits until no agent is asked any more, and no job runs.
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

    fn restart(&mut self) {
        self.c.restart();
        self.cookie = sign_in(&self.c);
    }

    fn switch(&self, plugin: &str, agent: usize, on: bool) -> String {
        let path = format!("{INSTALLED}/{plugin}/agents/{}", self.ids[agent]);
        let body = json!({ "on": on }).to_string();
        started(&browser(&self.c, &self.cookie, "PUT", &path, Some(&body)))
    }

    /// `jira true` for each of the Hub's plugins in `kind`, and whether it is on.
    fn has(&self, kind: &str) -> Vec<String> {
        let mut plugins = self.fake.plugins(kind);
        plugins.retain(|p| p.ours);
        plugins.sort_by(|a, b| a.name.cmp(&b.name));
        let text = |p: Found| format!("{} {}", p.name, p.enabled);
        plugins.into_iter().map(text).collect()
    }

    /// Every call that changed an agent.
    fn changes(&self) -> Vec<String> {
        let mut calls = self.fake.calls();
        calls.retain(|call| !call.ends_with(" list") && !call.contains(" convert "));
        calls
    }

    fn rows(&self) -> i64 {
        let sql = "SELECT count(*) FROM plugin_pending";
        self.c.db().query_row(sql, [], |r| r.get(0)).unwrap()
    }

    /// `pending` of the plugin in the agent, as the list has it.
    fn pending(&self, plugin: &str, agent: usize) -> Value {
        let row = row(&list(&self.c, &self.cookie), plugin);
        row["agents"][agent]["pending"].clone()
    }
}

#[test]
fn a_new_agent_gets_every_plugin() {
    let mut hub = Hub::new(&["claude"]);
    for plugin in ["jira", "wiki"] {
        hub.put_in_store(plugin);
        hub.put("claude", plugin, true);
    }
    write_fake_cli(&hub.c.bin(), "codex", "1.0.0").unwrap();
    fs::create_dir_all(default_dir(&hub.c, "codex")).unwrap();
    hub.ids.push(agent(&hub.c, "codex", "B", None));
    wait_until("both", || hub.has("codex") == ["jira false", "wiki false"]);
    hub.settled();
    assert_eq!(hub.has("claude"), ["jira true", "wiki true"]);
    assert_eq!(hub.rows(), 0);
    assert!(jobs(&hub.c, &hub.cookie).is_empty());
    // What a project's page calls not installed.
    let listed = list(&hub.c, &hub.cookie);
    assert_eq!(states(&listed, "jira"), ["on", "off"]);
    assert_eq!(states(&listed, "wiki"), ["on", "off"]);
}

#[test]
fn what_is_missing_is_filled_in() {
    let mut hub = Hub::new(&["claude", "codex"]);
    hub.put_in_store("jira");
    hub.put_in_store("wiki");
    hub.put("claude", "jira", true);
    hub.put("codex", "wiki", true);
    hub.check();
    assert_eq!(hub.has("claude"), ["jira true", "wiki false"]);
    assert_eq!(hub.has("codex"), ["jira false", "wiki true"]);

    hub.fake.take("claude", "wiki");
    hub.restart();
    wait_until("the start to look", || hub.has("claude").len() == 2);
    hub.settled();
    assert_eq!(hub.has("claude"), ["jira true", "wiki false"]);
    assert_eq!(hub.rows(), 0);
}

#[test]
fn it_is_a_job_like_that_of_a_start() {
    let hub = Hub::new(&["claude"]);
    hub.put_in_store("jira");
    let held = hub.fake.hold("claude", "install_copy");
    hub.ask_to_check();
    wait_until("claude", || hub.fake.has_waited("claude", "install_copy"));
    let shown = jobs(&hub.c, &hub.cookie);
    assert_eq!(
        shown,
        [json!({
            "id": shown[0]["id"], "kind": "settle", "plugin": null, "marketplace": null,
            "agent": null, "url": null, "state": "running", "step": "updating",
            "error": null, "failures": [],
        })]
    );
    // It is about to do it.
    assert_eq!(hub.rows(), 1);
    assert_eq!(hub.pending("jira", 0), Value::Null);
    held.add_permits(9);
    hub.settled();
    assert_eq!(hub.has("claude"), ["jira false"]);
}

#[test]
fn agents_that_are_left_alone() {
    let hub = Hub::new(&["claude", "codex", "agy"]);
    let files = [("skills/a/SKILL.md", SKILL), (".mcp.json", MCP)];
    put_in_store(&hub.c, "01GONE", "odd", &files);
    hub.put_in_store("jira");
    // One cannot use it, one has its own, and one has only what is on.
    hub.fake.cannot_use("claude", "odd");
    hub.fake
        .put("claude", own("Jira", Some("qa"), "1.0.0", true));
    hub.fake.fail("codex", "list", "codex cannot be read");
    hub.check();
    assert!(hub.changes().is_empty(), "{:?}", hub.changes());
    assert!(jobs(&hub.c, &hub.cookie).is_empty());

    // It can be read now.
    hub.fake.mend("codex", "list");
    hub.check();
    assert_eq!(hub.has("codex"), ["jira false", "odd false"]);
    assert!(hub.has("claude").is_empty());
    assert!(hub.has("agy").is_empty());

    // An agent whose CLI is gone, and is there again.
    hub.fake.reset("codex");
    fs::rename(hub.c.bin(), hub.c.dir.path().join("away")).unwrap();
    fs::create_dir(hub.c.bin()).unwrap();
    write_fake_cli(&hub.c.bin(), "claude", "1.0.0").unwrap();
    hub.check();
    assert!(hub.has("codex").is_empty());
    write_fake_cli(&hub.c.bin(), "codex", "1.0.0").unwrap();
    hub.check();
    assert_eq!(hub.has("codex"), ["jira false", "odd false"]);
}

#[test]
fn a_stop_before_it_is_off() {
    let mut hub = Hub::new(&["codex"]);
    hub.put_in_store("jira");
    let held = hub.fake.hold("codex", "install_copy done");
    hub.ask_to_check();
    wait_until("codex", || {
        hub.fake.has_waited("codex", "install_copy done")
    });
    assert_eq!(hub.has("codex"), ["jira true"]);
    hub.restart();
    held.add_permits(9);
    wait_until("the start", || hub.has("codex") == ["jira false"]);
    hub.settled();
    assert_eq!(hub.rows(), 0);
    assert_eq!(
        hub.changes(),
        ["codex install_copy jira", "codex set_on jira false"]
    );
}

#[test]
fn one_that_fails_waits_for_its_user() {
    let hub = Hub::new(&["claude", "codex"]);
    hub.put_in_store("jira");
    hub.fake
        .fail_times("claude", "install_copy", "claude said no", 1);
    hub.check();
    assert_eq!(hub.has("codex"), ["jira false"]);
    assert!(hub.has("claude").is_empty());
    assert_eq!(hub.pending("jira", 0)["error"], "claude said no");
    let failed = &jobs(&hub.c, &hub.cookie)[0];
    let why = json!([{ "agent": hub.ids[0], "message": "claude said no" }]);
    assert_eq!(failed["failures"], why);

    let before = hub.changes();
    hub.check();
    assert_eq!(hub.changes(), before);
    assert_eq!(hub.pending("jira", 0)["error"], "claude said no");

    let path = format!("{INSTALLED}/jira/agents/{}/settle", hub.ids[0]);
    let again = started(&browser(&hub.c, &hub.cookie, "POST", &path, Some("{}")));
    assert_eq!(ended(&hub.c, &hub.cookie, &again), None);
    assert_eq!(hub.has("claude"), ["jira false"]);
    assert_eq!(hub.pending("jira", 0), Value::Null);
}

#[test]
fn a_try_again_installs_what_is_not_there() {
    let hub = Hub::new(&["claude", "agy"]);
    hub.put_in_store("jira");
    for (agent, kind, has) in [(0, "claude", &["jira false"][..]), (1, "agy", &[])] {
        let path = format!("{INSTALLED}/jira/agents/{}/settle", hub.ids[agent]);
        let job = started(&browser(&hub.c, &hub.cookie, "POST", &path, Some("{}")));
        assert_eq!(ended(&hub.c, &hub.cookie, &job), None);
        assert_eq!(hub.has(kind), has);
    }
}

#[test]
fn a_switch_goes_before_the_rest() {
    let hub = Hub::new(&["claude"]);
    for plugin in ["a", "b", "c"] {
        hub.put_in_store(plugin);
    }
    hub.fake
        .fail_times("claude", "install_copy", "claude said no", 1);
    let held = hub.fake.hold("claude", "install_copy");
    hub.ask_to_check();
    wait_until("claude", || hub.fake.has_waited("claude", "install_copy"));
    let switched = hub.switch("c", 0, true);
    held.add_permits(1);
    assert_eq!(ended(&hub.c, &hub.cookie, &switched), None);
    let changes = hub.changes();
    assert_eq!(changes[..2], ["claude install_copy a", "claude turn_on c"]);
    held.add_permits(9);
    hub.settled();
    assert_eq!(hub.has("claude"), ["b false", "c true"]);
    // What failed before the switch is still told.
    let shown = jobs(&hub.c, &hub.cookie);
    assert_eq!(shown.len(), 1, "{shown:?}");
    let why = json!([{ "agent": hub.ids[0], "message": "claude said no" }]);
    assert_eq!(shown[0]["failures"], why);
}

#[test]
fn an_agent_added_while_others_are_filled() {
    let mut hub = Hub::new(&["claude"]);
    hub.put_in_store("jira");
    let held = hub.fake.hold("claude", "install_copy");
    hub.ask_to_check();
    wait_until("claude", || hub.fake.has_waited("claude", "install_copy"));
    write_fake_cli(&hub.c.bin(), "codex", "1.0.0").unwrap();
    fs::create_dir_all(default_dir(&hub.c, "codex")).unwrap();
    hub.ids.push(agent(&hub.c, "codex", "B", None));
    // The job that runs saw what was missing before.
    wait_until("codex to be looked at", || {
        hub.fake.calls().contains(&"codex list".to_string())
    });
    std::thread::sleep(Duration::from_millis(500));
    held.add_permits(9);
    wait_until("codex", || hub.has("codex") == ["jira false"]);
    hub.settled();
    assert_eq!(hub.has("claude"), ["jira false"]);
}

#[test]
fn nothing_to_do() {
    let quiet = |hub: &Hub| {
        hub.ask_to_check();
        std::thread::sleep(Duration::from_millis(700));
        assert!(jobs(&hub.c, &hub.cookie).is_empty());
    };
    // Nothing in the store, then nobody to have it.
    let hub = Hub::new(&["claude"]);
    quiet(&hub);
    assert!(hub.fake.calls().is_empty());
    let empty = Hub::new(&[]);
    empty.put_in_store("jira");
    quiet(&empty);
    assert!(empty.fake.calls().is_empty());

    hub.put_in_store("jira");
    hub.put("claude", "jira", true);
    hub.check();
    assert!(jobs(&hub.c, &hub.cookie).is_empty());
    assert_eq!(hub.fake.calls(), ["claude list"]);
}
