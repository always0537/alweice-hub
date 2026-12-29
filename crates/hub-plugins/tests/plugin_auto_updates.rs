//! Plugins that are updated without being asked (PRD-67). Marketplaces are Git repositories on this
//! machine and the agents' plugins are in memory (`common::plugins`); no real CLI and no real
//! account is ever touched.

#![cfg(feature = "testing")]

mod common;

use std::fs;
use std::time::Duration;

use common::live::wait_until;
use common::machines::{browser, eventually};
use common::plugins::{
    FakePlugins, INSTALLED, JOBS, MARKETPLACES, Repo, SKILL, add, core_with_agents_and, ended,
    jobs, list, refresh, row, started, states, store,
};
use common::{Resp, TestCore, sign_in};
use hub_agent::plugins::Marker;
use hub_plugins::Hooks;
use serde_json::{Value, json};

const HOUR: i64 = 60 * 60;
const MCP: &str = r#"{"mcpServers":{"odd":{"command":"x"}}}"#;
const KINDS: [&str; 3] = ["claude", "codex", "agy"];

/// Three agents, `A` to `C`: one that keeps no copy, one where a copy that is installed is on,
/// and one with folders and without off. `jira` 1 and `wiki` 1 are installed in all of them.
struct Hub {
    c: TestCore,
    cookie: String,
    fake: FakePlugins,
    ids: Vec<String>,
    repo: Repo,
    market: String,
}

impl Hub {
    /// One that looks for what is due only when it is asked to.
    fn new() -> Hub {
        Hub::with(|hooks| hooks.auto_updates = Some(true))
    }

    /// One that looks for what is due several times a second.
    fn looking() -> Hub {
        Hub::with(|hooks| {
            hooks.auto_updates = Some(true);
            hooks.sync = Some(Duration::from_millis(200));
        })
    }

    fn with(configure: impl FnOnce(&mut Hooks)) -> Hub {
        let (c, cookie, fake, ids) = core_with_agents_and(&KINDS, |c| configure(c.hooks_mut()));
        fake.turn_on_copies("codex");
        fake.have_one_per_name("agy");
        let plugin = |name: &str| json!({ "name": name, "source": format!("./{name}") });
        let offered = json!({ "name": "qa", "plugins": [plugin("jira"), plugin("wiki")] });
        let repo = Repo::market(&c, "qa", &offered, &[]);
        let mut hub = Hub {
            c,
            cookie,
            fake,
            ids,
            repo,
            market: String::new(),
        };
        hub.commit("1", &[]);
        hub.market = add(&hub.c, &hub.cookie, &hub.repo.url());
        for name in ["jira", "wiki"] {
            let body = json!({ "marketplace": hub.market, "plugin": name });
            assert_eq!(hub.run("POST", INSTALLED, Some(body)), None, "{name}");
        }
        hub
    }

    /// Both plugins are of this version in the marketplace's repository, which has these files too.
    fn commit(&self, version: &str, more: &[(&str, &str)]) {
        let manifest = json!({ "version": format!("{version}.0.0") }).to_string();
        let skill = format!("{SKILL}{version}");
        let mut files = Vec::new();
        for name in ["jira", "wiki"] {
            files.push((format!("{name}/.claude-plugin/plugin.json"), &*manifest));
            files.push((format!("{name}/skills/a/SKILL.md"), &*skill));
        }
        let files = files.iter().map(|(path, text)| (&**path, *text));
        self.repo
            .commit(&files.chain(more.iter().copied()).collect::<Vec<_>>());
    }

    fn send(&self, method: &str, path: &str, body: Option<Value>) -> Resp {
        let body = body.map(|body| body.to_string());
        browser(&self.c, &self.cookie, method, path, body.as_deref())
    }

    /// How the job failed that this request starts, or `None` when it worked.
    fn run(&self, method: &str, path: &str, body: Option<Value>) -> Option<Value> {
        let job = started(&self.send(method, path, body));
        ended(&self.c, &self.cookie, &job)
    }

    /// Downloads the marketplace again.
    fn refresh(&self) {
        let job = started(&refresh(&self.c, &self.cookie, &self.market));
        assert_eq!(ended(&self.c, &self.cookie, &job), None);
    }

    /// Presses `Update`; how that failed.
    fn update(&self, name: &str) -> Option<Value> {
        self.run(
            "POST",
            &format!("{INSTALLED}/{name}/update"),
            Some(json!({})),
        )
    }

    fn set_auto(&self, path: &str, on: bool) {
        let path = format!("{path}/auto-update");
        let r = self.send("PUT", &path, Some(json!({ "on": on })));
        assert_eq!((r.status, r.body.as_str()), (204, ""));
    }

    fn set_plugin(&self, name: &str, on: bool) {
        self.set_auto(&format!("{INSTALLED}/{name}"), on);
    }

    fn set_marketplace(&self, on: bool) {
        self.set_auto(&format!("{MARKETPLACES}/{}", self.market), on);
    }

    fn switch(&self, name: &str, agent: usize, on: bool) -> Option<Value> {
        let path = format!("{INSTALLED}/{name}/agents/{}", self.ids[agent]);
        self.run("PUT", &path, Some(json!({ "on": on })))
    }

    /// Moves the clock, and signs in again, as the browser is locked then.
    fn later(&mut self, secs: i64) {
        self.c.clock.advance(secs);
        self.cookie = sign_in(&self.c);
    }

    fn list(&self) -> Value {
        list(&self.c, &self.cookie)
    }

    fn row(&self, name: &str) -> Value {
        row(&self.list(), name)
    }

    fn states(&self, name: &str) -> Vec<String> {
        states(&self.list(), name)
    }

    /// The version of the skill in the store.
    fn in_store(&self, name: &str) -> String {
        let skill = store(&self.c).join(format!("plugins/{name}/skills/a/SKILL.md"));
        // Not there while it is replaced.
        let text = fs::read_to_string(skill).unwrap_or_default();
        text.strip_prefix(SKILL).unwrap_or_default().to_string()
    }

    /// Whether the copy of `kind` is what the store holds, and whether it is on; `None` without
    /// one.
    fn copy(&self, kind: &str, name: &str) -> Option<(bool, bool)> {
        let packed = Marker::read(&store(&self.c).join("plugins").join(name));
        let plugins = self.fake.plugins(kind);
        let own = plugins.iter().find(|p| p.name == name && p.ours)?;
        Some((own.packed == packed, own.enabled))
    }

    /// Waits until the store has this version of the plugin, and no job and no check goes on.
    fn has(&self, name: &str, version: &str) {
        eventually(Duration::from_secs(30), "the update", || {
            self.in_store(name) == version && self.is_quiet()
        });
    }

    fn is_quiet(&self) -> bool {
        let r = self.send("GET", JOBS, None);
        assert_eq!(r.status, 200, "{}", r.body);
        let now = r.json();
        let mut jobs = now["jobs"].as_array().unwrap().iter();
        let mut checks = now["checks"].as_array().unwrap().iter();
        jobs.all(|job| job["state"] == "failed") && checks.all(|check| check["checking"] == false)
    }

    /// Every job that is there by kind and plugin.
    fn jobs(&self) -> Vec<String> {
        let jobs = jobs(&self.c, &self.cookie).into_iter();
        let text = |job: Value| format!("{} {}", job["kind"], job["plugin"]).replace('"', "");
        jobs.map(text).collect()
    }
}

#[test]
fn a_newer_one_is_taken_by_itself() {
    let mut hub = Hub::looking();
    hub.commit("2", &[]);
    let held = hub.fake.hold("codex", "install_copy");
    hub.refresh();
    wait_until("codex to be asked", || {
        hub.fake.has_waited("codex", "install_copy")
    });
    assert_eq!(hub.jobs(), ["update jira", "update wiki"]);
    held.add_permits(99);
    let is_new = |hub: &Hub, version: &str| {
        for name in ["jira", "wiki"] {
            hub.has(name, version);
            assert_eq!(hub.copy("codex", name), Some((true, true)));
            assert_eq!(hub.copy("agy", name), Some((true, true)));
            assert_eq!(hub.states(name), ["on", "on", "on"]);
            let row = hub.row(name);
            assert_eq!(row["update"], Value::Null);
            assert_eq!(row["version"], format!("{version}.0.0"));
        }
        assert!(hub.jobs().is_empty());
    };
    is_new(&hub, "2");

    // The check of every hour.
    hub.commit("3", &[]);
    hub.later(HOUR);
    is_new(&hub, "3");

    hub.set_marketplace(false);
    hub.commit("4", &[]);
    hub.refresh();
    is_new(&hub, "4");
}

#[test]
fn one_that_is_off_waits_for_its_user() {
    let hub = Hub::new();
    hub.set_plugin("jira", false);
    hub.commit("2", &[]);
    hub.refresh();
    hub.has("wiki", "2");
    assert_eq!(hub.in_store("jira"), "1");
    assert_eq!(hub.row("jira")["update"]["version"], "2.0.0");
    assert_eq!(hub.update("jira"), None);
    assert_eq!(hub.in_store("jira"), "2");
}

#[test]
fn turning_it_on_updates_at_once() {
    let hub = Hub::new();
    hub.set_plugin("jira", false);
    hub.commit("2", &[]);
    hub.refresh();
    hub.has("wiki", "2");
    assert_eq!(hub.in_store("jira"), "1");
    // No time goes by, and nothing else is looked at.
    hub.set_plugin("jira", true);
    hub.has("jira", "2");
}

#[test]
fn what_was_off_stays_off() {
    let hub = Hub::new();
    assert_eq!(hub.switch("jira", 0, false), None);
    assert_eq!(hub.switch("jira", 1, false), None);
    let set = "INSERT INTO project_switches (kind, project_key, plugin, is_on)
               VALUES (?1, 'p', 'jira', ?2)";
    for (kind, on) in [("claude", true), ("codex", true), ("agy", false)] {
        hub.c.db().execute(set, (kind, on)).unwrap();
    }
    let rows = |hub: &Hub| -> String {
        let sql = "SELECT group_concat(kind || project_key || plugin || is_on, ' ')
                   FROM (SELECT * FROM project_switches ORDER BY kind)";
        hub.c.db().query_row(sql, [], |r| r.get(0)).unwrap()
    };
    let before = rows(&hub);
    hub.commit("2", &[("wiki/.mcp.json", MCP)]);
    hub.fake.cannot_use("codex", "odd");
    hub.refresh();
    hub.has("jira", "2");
    hub.has("wiki", "2");
    assert_eq!(hub.states("jira"), ["off", "off", "on"]);
    assert_eq!(hub.copy("codex", "jira"), Some((true, false)));
    assert_eq!(rows(&hub), before);

    assert_eq!(hub.states("wiki"), ["on", "cant_use", "on"]);
    assert_eq!(hub.copy("codex", "wiki"), Some((true, false)));
    assert_eq!(hub.copy("agy", "wiki"), Some((true, true)));
}

#[test]
fn more_servers_are_fine_and_hooks_are_not() {
    let hub = Hub::new();
    let calls = hub.fake.calls().len();
    let more = [("wiki/.mcp.json", MCP), ("jira/hooks/hooks.json", "{}")];
    hub.commit("2", &more);
    hub.refresh();
    hub.has("wiki", "2");
    assert_eq!(hub.row("wiki")["mcpServers"], 1);
    assert_eq!(hub.in_store("jira"), "1");
    assert_eq!(hub.row("jira")["update"]["blocked"], "extras");
    assert!(hub.jobs().is_empty());
    let calls = hub.fake.calls().split_off(calls);
    assert!(!calls.iter().any(|call| call.contains("jira")), "{calls:?}");
}

#[test]
fn one_that_is_going_is_left_alone() {
    let hub = Hub::new();
    hub.fake.fail("codex", "remove", "codex said no");
    let path = format!("{INSTALLED}/jira");
    assert!(hub.run("DELETE", &path, None).is_some());
    let left = "INSERT INTO plugin_pending (agent_id, plugin, is_on, own, had_ours, error)
                VALUES (?1, 'jira', 1, NULL, 1, 'no')";
    hub.c.db().execute(left, [&hub.ids[1]]).unwrap();
    let calls = hub.fake.calls().len();
    hub.commit("2", &[]);
    hub.refresh();
    hub.has("wiki", "2");
    assert_eq!(hub.in_store("jira"), "1");
    assert_eq!(hub.jobs(), ["remove jira"]);
    let calls = hub.fake.calls().split_off(calls);
    assert!(!calls.iter().any(|call| call.contains("jira")), "{calls:?}");
}

#[test]
fn it_is_off_for_now() {
    let mut hub = Hub::with(|hooks| hooks.sync = Some(Duration::from_millis(200)));
    hub.commit("2", &[]);
    hub.refresh();
    hub.later(HOUR);
    let looks = || {
        let calls = hub.fake.calls();
        calls.iter().filter(|call| *call == "claude list").count()
    };
    let before = looks();
    wait_until("some looks", || looks() >= before + 3);
    for name in ["jira", "wiki"] {
        assert_eq!(hub.in_store(name), "1");
        assert_eq!(hub.row(name)["update"]["version"], "2.0.0");
    }
    // A job that was asked for before would be done by now.
    assert_eq!(hub.update("wiki"), None);
    assert_eq!([hub.in_store("jira"), hub.in_store("wiki")], ["1", "2"]);
}
