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
    jobs, list, own, refresh, row, started, states, store,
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

    /// Presses `Try again`; how that failed.
    fn settle(&self, name: &str, agent: usize) -> Option<Value> {
        let path = format!("{INSTALLED}/{name}/agents/{}/settle", self.ids[agent]);
        self.run("POST", &path, Some(json!({})))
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

    /// Has the core look at the agents, and for what is due, at least twice more.
    fn let_it_look(&self) {
        let looks = || {
            let calls = self.fake.calls();
            calls.iter().filter(|call| *call == "claude list").count()
        };
        let before = looks();
        wait_until("some looks", || looks() >= before + 3);
    }

    /// How often `call` was made.
    fn count(&self, call: &str) -> usize {
        let calls = self.fake.calls();
        calls.iter().filter(|there| *there == call).count()
    }

    /// What is still to be done: the agent's number, the plugin, whether it is to be on, the
    /// marketplace of the user's own copy that is to go, and why it failed.
    fn left(&self) -> Vec<String> {
        let db = self.c.db();
        let sql = "SELECT agent_id, plugin || ' ' || is_on || ' ' || ifnull(own, '-') || ' ' ||
                       ifnull(error, '-')
                   FROM plugin_pending ORDER BY plugin, rowid";
        let mut rows = db.prepare(sql).unwrap();
        let read = |r: &rusqlite::Row| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?));
        let rows = rows.query_map([], read).unwrap().map(Result::unwrap);
        let at = |id: String| self.ids.iter().position(|there| *there == id).unwrap();
        rows.map(|(id, rest)| format!("{} {rest}", at(id)))
            .collect()
    }

    /// Waits until this is all that is left to do, and no job goes on.
    fn has_left(&self, expected: &[&str]) {
        eventually(Duration::from_secs(30), "the agents", || {
            self.left() == expected && self.is_quiet()
        });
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
    hub.let_it_look();
    for name in ["jira", "wiki"] {
        assert_eq!(hub.in_store(name), "1");
        assert_eq!(hub.row(name)["update"]["version"], "2.0.0");
    }
    // A job that was asked for before would be done by now.
    assert_eq!(hub.update("wiki"), None);
    assert_eq!([hub.in_store("jira"), hub.in_store("wiki")], ["1", "2"]);
}

/// In an hour and not before, the Hub does what is left in Codex, where `method` fails until then.
fn is_tried_in_an_hour(hub: &mut Hub, method: &str) {
    let calls = |hub: &Hub| {
        let start = format!("codex {method} ");
        let calls = hub.fake.calls().into_iter();
        calls.filter(|call| call.starts_with(&start)).count()
    };
    let before = calls(hub);
    hub.later(HOUR - 1);
    hub.let_it_look();
    assert_eq!(calls(hub), before);
    hub.fake.mend("codex", method);
    hub.later(1);
    hub.has_left(&[]);
}

#[test]
fn an_agent_that_failed_is_tried_again() {
    let mut hub = Hub::looking();
    hub.commit("2", &[]);
    hub.fake.fail("codex", "install_copy", "no");
    hub.refresh();
    hub.has_left(&["1 jira 1 - no", "1 wiki 1 - no"]);
    for name in ["jira", "wiki"] {
        assert_eq!(hub.in_store(name), "2");
        assert_eq!(hub.copy("codex", name), Some((false, true)));
        assert_eq!(hub.copy("agy", name), Some((true, true)));
        assert_eq!(hub.row(name)["agents"][1]["pending"]["error"], "no");
    }
    is_tried_in_an_hour(&mut hub, "install_copy");
    for name in ["jira", "wiki"] {
        assert_eq!(hub.copy("codex", name), Some((true, true)));
        assert_eq!(hub.row(name)["agents"][1]["pending"], Value::Null);
    }

    // Nothing newer: what could not be put back, and then not be turned off either. The plugin
    // that does not update itself waits for its user.
    hub.set_plugin("wiki", false);
    hub.fake.fail("codex", "install_copy", "no");
    for name in ["jira", "wiki"] {
        hub.fake.take("codex", name);
    }
    hub.has_left(&["1 jira 1 - no", "1 wiki 1 - no"]);
    assert!(hub.switch("jira", 1, false).is_some());
    assert_eq!(hub.left(), ["1 jira 0 - no", "1 wiki 1 - no"]);
    hub.later(HOUR - 1);
    let before = hub.count("codex install_copy jira");
    hub.let_it_look();
    assert_eq!(hub.count("codex install_copy jira"), before);
    hub.fake.mend("codex", "install_copy");
    hub.later(1);
    hub.has_left(&["1 wiki 1 - no"]);
    assert_eq!(hub.copy("codex", "jira"), Some((true, false)));
    assert_eq!(hub.copy("codex", "wiki"), None);
}

#[test]
fn a_move_waits_for_its_user() {
    let mut hub = Hub::looking();
    let row = "INSERT INTO plugin_pending (agent_id, plugin, is_on, own, had_ours, error)
               VALUES (?1, ?2, 1, 'qa', 1, 'busy')";
    for name in ["jira", "wiki"] {
        hub.fake.put("codex", own(name, Some("qa"), "0.5.0", true));
        hub.c.db().execute(row, [&hub.ids[1], name]).unwrap();
    }
    // Of `wiki` there is no newer one that is taken.
    hub.commit("2", &[("wiki/hooks/hooks.json", "{}")]);
    hub.refresh();
    hub.has("jira", "2");
    let moves = ["1 jira 1 qa busy", "1 wiki 1 qa busy"];
    hub.has_left(&moves);
    assert_eq!(hub.copy("agy", "jira"), Some((true, true)));
    assert_eq!(hub.copy("codex", "jira"), Some((false, true)));
    // What this look has for `wiki` comes after the update.
    hub.commit("3", &[]);
    hub.later(HOUR);
    hub.has("jira", "3");
    hub.has_left(&moves);
    let has_own = |hub: &Hub, name: &str| {
        let plugins = hub.fake.plugins("codex");
        plugins.iter().any(|p| p.name == name && !p.ours)
    };
    assert!(has_own(&hub, "jira") && has_own(&hub, "wiki"));

    assert_eq!(hub.settle("jira", 1), None);
    assert_eq!(hub.left(), moves[1..]);
    assert!(!has_own(&hub, "jira"));
    assert_eq!(hub.copy("codex", "jira"), Some((true, true)));
}

#[test]
fn an_agent_that_cannot_be_read_is_tried_again() {
    let mut hub = Hub::looking();
    hub.fake.fail("claude", "list", "no");
    hub.fake.fail("codex", "list", "no");
    hub.let_it_look();
    let forget = "DELETE FROM plugin_settings WHERE plugin = 'wiki'";
    assert_eq!(hub.c.db().execute(forget, []).unwrap(), 3);
    hub.commit("2", &[]);
    hub.refresh();
    hub.has("wiki", "2");
    // The one that keeps no copy has the new one all the same.
    hub.has_left(&["1 jira 1 - no"]);
    assert_eq!(hub.in_store("jira"), "2");
    assert_eq!(hub.copy("codex", "jira"), Some((false, true)));
    is_tried_in_an_hour(&mut hub, "list");
    assert_eq!(hub.copy("codex", "jira"), Some((true, true)));
}

#[test]
fn tries_again_with_every_marketplace_off() {
    let mut hub = Hub::looking();
    hub.set_marketplace(false);
    hub.commit("2", &[]);
    hub.fake.fail("codex", "install_copy", "no");
    hub.refresh();
    hub.has_left(&["1 jira 1 - no", "1 wiki 1 - no"]);
    is_tried_in_an_hour(&mut hub, "install_copy");
    assert_eq!(hub.copy("codex", "jira"), Some((true, true)));
}

/// Only Windows keeps a folder with an open file in it from being moved.
#[cfg(windows)]
#[test]
fn one_in_use_is_tried_again() {
    let mut hub = Hub::looking();
    let open = fs::File::open(store(&hub.c).join("plugins/jira/skills/a/SKILL.md")).unwrap();
    hub.commit("2", &[]);
    let before = KINDS.map(|kind| hub.copy(kind, "jira"));
    hub.refresh();
    hub.has("wiki", "2");
    let error = json!({
        "code": "IN_USE",
        "message": "Some of its files are in use. End the conversations that use it, \
                    then try again.",
    });
    wait_until("the reason", || hub.row("jira")["autoError"] == error);
    assert_eq!(hub.row("wiki")["autoError"], Value::Null);
    assert_eq!(hub.in_store("jira"), "1");
    assert_eq!(KINDS.map(|kind| hub.copy(kind, "jira")), before);
    assert_eq!(hub.left(), [""; 0]);

    drop(open);
    hub.later(HOUR);
    hub.has("jira", "2");
    assert_eq!(hub.row("jira")["autoError"], Value::Null);
}

#[test]
fn says_why_it_was_not_replaced() {
    let mut hub = Hub::new();
    let skill = |version: &str| format!("{SKILL}{version}");
    let far = Repo::new(&hub.c, "far", &[("skills/a/SKILL.md", &skill("1"))]);
    let source = json!({ "source": "url", "url": far.url() });
    let offered = json!({ "name": "more", "plugins": [{ "name": "far", "source": source }] });
    let repo = Repo::market(&hub.c, "more", &offered, &[]);
    hub.market = add(&hub.c, &hub.cookie, &repo.url());
    let install = json!({ "marketplace": hub.market, "plugin": "far" });
    assert_eq!(hub.run("POST", INSTALLED, Some(install)), None);
    let away = far.dir.with_extension("away");
    let error = |hub: &Hub| hub.row("far")["autoError"].clone();

    // Turned on when a newer one is known and cannot be downloaded any more.
    let fail = |hub: &Hub, version: &str| {
        hub.set_plugin("far", false);
        assert_eq!(error(hub), Value::Null);
        far.commit(&[("skills/a/SKILL.md", &skill(version))]);
        hub.refresh();
        eventually(Duration::from_secs(30), "the check", || {
            hub.is_quiet() && !hub.row("far")["update"].is_null()
        });
        fs::rename(&far.dir, &away).unwrap();
        hub.set_plugin("far", true);
        wait_until("the reason", || !error(hub).is_null());
        assert_eq!(error(hub)["code"], "DOWNLOAD_FAILED");
        assert!(error(hub)["message"].is_string());
        fs::rename(&away, &far.dir).unwrap();
    };
    fail(&hub, "2");
    hub.c.restart();
    hub.cookie = sign_in(&hub.c);
    assert_eq!(error(&hub)["code"], "DOWNLOAD_FAILED");
    assert_eq!(hub.in_store("far"), "1");

    assert_eq!(hub.update("far"), None);
    assert_eq!(hub.in_store("far"), "2");
    assert_eq!(error(&hub), Value::Null);

    fail(&hub, "3");
    hub.set_plugin("far", false);
    assert_eq!(error(&hub), Value::Null);

    fail(&hub, "4");
    assert_eq!(hub.run("DELETE", &format!("{INSTALLED}/far"), None), None);
    assert_eq!(hub.row("far")["installed"], false);
    assert_eq!(error(&hub), Value::Null);
}
