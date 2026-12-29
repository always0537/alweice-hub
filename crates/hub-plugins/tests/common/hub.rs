//! A core whose plugins update themselves (PRD-67), with a marketplace and three agents.

use std::fs;
use std::time::Duration;

use hub_agent::plugins::Marker;
use hub_plugins::Hooks;
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedReceiver;

use super::live::wait_until;
use super::machines::{browser, eventually};
use super::plugins::{
    FakePlugins, INSTALLED, JOBS, MARKETPLACES, Repo, SKILL, add, core_with_agents_and_notices,
    ended, jobs, list, refresh, row, started, states, store,
};
use super::{Resp, TestCore, sign_in};

pub const HOUR: i64 = 60 * 60;
pub const MCP: &str = r#"{"mcpServers":{"odd":{"command":"x"}}}"#;
pub const KINDS: [&str; 3] = ["claude", "codex", "agy"];

/// Three agents, `A` to `C`: one that keeps no copy, one where a copy that is installed is on,
/// and one with folders and without off. `jira` 1 and `wiki` 1 are installed in all of them.
pub struct Hub {
    pub c: TestCore,
    pub cookie: String,
    pub fake: FakePlugins,
    pub ids: Vec<String>,
    pub repo: Repo,
    pub market: String,
    /// What the core has to tell of the plugins.
    notices: UnboundedReceiver<Value>,
}

impl Hub {
    /// One that looks for what is due only when it is asked to.
    pub fn new() -> Hub {
        Hub::with(|hooks| hooks.auto_updates = Some(true))
    }

    /// One that looks for what is due several times a second.
    pub fn looking() -> Hub {
        Hub::with(|hooks| {
            hooks.auto_updates = Some(true);
            hooks.sync = Some(Duration::from_millis(200));
        })
    }

    pub fn with(configure: impl FnOnce(&mut Hooks)) -> Hub {
        let (core, notices) = core_with_agents_and_notices(&KINDS, |c| configure(c.hooks_mut()));
        let (c, cookie, fake, ids) = core;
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
            notices,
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
    pub fn commit(&self, version: &str, more: &[(&str, &str)]) {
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

    pub fn send(&self, method: &str, path: &str, body: Option<Value>) -> Resp {
        let body = body.map(|body| body.to_string());
        browser(&self.c, &self.cookie, method, path, body.as_deref())
    }

    /// How the job failed that this request starts, or `None` when it worked.
    pub fn run(&self, method: &str, path: &str, body: Option<Value>) -> Option<Value> {
        let job = started(&self.send(method, path, body));
        ended(&self.c, &self.cookie, &job)
    }

    /// Downloads the marketplace again.
    pub fn refresh(&self) {
        let job = started(&refresh(&self.c, &self.cookie, &self.market));
        assert_eq!(ended(&self.c, &self.cookie, &job), None);
    }

    /// Presses `Update`; how that failed.
    pub fn update(&self, name: &str) -> Option<Value> {
        self.run(
            "POST",
            &format!("{INSTALLED}/{name}/update"),
            Some(json!({})),
        )
    }

    pub fn set_auto(&self, path: &str, on: bool) {
        let path = format!("{path}/auto-update");
        let r = self.send("PUT", &path, Some(json!({ "on": on })));
        assert_eq!((r.status, r.body.as_str()), (204, ""));
    }

    pub fn set_plugin(&self, name: &str, on: bool) {
        self.set_auto(&format!("{INSTALLED}/{name}"), on);
    }

    pub fn set_marketplace(&self, on: bool) {
        self.set_auto(&format!("{MARKETPLACES}/{}", self.market), on);
    }

    pub fn switch(&self, name: &str, agent: usize, on: bool) -> Option<Value> {
        let path = format!("{INSTALLED}/{name}/agents/{}", self.ids[agent]);
        self.run("PUT", &path, Some(json!({ "on": on })))
    }

    /// Presses `Try again`; how that failed.
    pub fn settle(&self, name: &str, agent: usize) -> Option<Value> {
        let path = format!("{INSTALLED}/{name}/agents/{}/settle", self.ids[agent]);
        self.run("POST", &path, Some(json!({})))
    }

    /// Moves the clock, and signs in again, as the browser is locked then.
    pub fn later(&mut self, secs: i64) {
        self.c.clock.advance(secs);
        self.cookie = sign_in(&self.c);
    }

    pub fn list(&self) -> Value {
        list(&self.c, &self.cookie)
    }

    pub fn row(&self, name: &str) -> Value {
        row(&self.list(), name)
    }

    pub fn states(&self, name: &str) -> Vec<String> {
        states(&self.list(), name)
    }

    /// The version of the skill in the store.
    pub fn in_store(&self, name: &str) -> String {
        let skill = store(&self.c).join(format!("plugins/{name}/skills/a/SKILL.md"));
        // Not there while it is replaced.
        let text = fs::read_to_string(skill).unwrap_or_default();
        text.strip_prefix(SKILL).unwrap_or_default().to_string()
    }

    /// Whether the copy of `kind` is what the store holds, and whether it is on; `None` without
    /// one.
    pub fn copy(&self, kind: &str, name: &str) -> Option<(bool, bool)> {
        let packed = Marker::read(&store(&self.c).join("plugins").join(name));
        let plugins = self.fake.plugins(kind);
        let own = plugins.iter().find(|p| p.name == name && p.ours)?;
        Some((own.packed == packed, own.enabled))
    }

    /// Waits until the store has this version of the plugin, and no job and no check goes on.
    pub fn has(&self, name: &str, version: &str) {
        eventually(Duration::from_secs(30), "the update", || {
            self.in_store(name) == version && self.is_quiet()
        });
    }

    /// The next notice, but for its id.
    pub fn told(&mut self) -> Value {
        let mut told = None;
        eventually(Duration::from_secs(30), "a notice", || {
            told = self.notices.try_recv().ok();
            told.is_some()
        });
        let mut told = told.unwrap();
        let id = told.as_object_mut().unwrap().remove("id").unwrap();
        assert_eq!(id.as_str().unwrap().len(), 26, "{id}");
        told
    }

    /// The id of the content the store has.
    pub fn content(&self, name: &str) -> String {
        let marker = Marker::read(&store(&self.c).join("plugins").join(name));
        marker.unwrap().content.unwrap()
    }

    /// The update that is still to be told.
    pub fn owed(&self, name: &str) -> Option<String> {
        let sql = "SELECT max(owed) FROM plugin_auto WHERE plugin = ?1";
        self.c.db().query_row(sql, [name], |r| r.get(0)).unwrap()
    }

    pub fn owe(&self, name: &str, content: &str, off: &[&str]) {
        let owed = json!({ "content": content, "off": off }).to_string();
        let sql = "INSERT INTO plugin_auto (plugin, owed) VALUES (?1, ?2)
                   ON CONFLICT (plugin) DO UPDATE SET owed = excluded.owed";
        self.c.db().execute(sql, [name, &owed]).unwrap();
    }

    /// Since when the plugin fails.
    pub fn plugin_fails(&self, name: &str) -> Option<i64> {
        let sql = "SELECT max(failing_since) FROM plugin_auto WHERE plugin = ?1";
        self.c.db().query_row(sql, [name], |r| r.get(0)).unwrap()
    }

    /// Since when the marketplace [`Hub::market`] fails.
    pub fn marketplace_fails(&self) -> Option<i64> {
        let sql = "SELECT failing_since FROM plugin_marketplaces WHERE id = ?1";
        let row = |r: &rusqlite::Row| r.get(0);
        self.c.db().query_row(sql, [&self.market], row).unwrap()
    }

    /// Adds a marketplace called `more` in the place of [`Hub::market`], and installs the plugin
    /// `far` of it, which is in the repository that is returned.
    pub fn add_far(&mut self) -> (Repo, Repo) {
        let skill = format!("{SKILL}1");
        let far = Repo::new(&self.c, "far", &[("skills/a/SKILL.md", &skill)]);
        let source = json!({ "source": "url", "url": far.url() });
        let offered = json!({ "name": "more", "plugins": [{ "name": "far", "source": source }] });
        let more = Repo::market(&self.c, "more", &offered, &[]);
        self.market = add(&self.c, &self.cookie, &more.url());
        let install = json!({ "marketplace": self.market, "plugin": "far" });
        assert_eq!(self.run("POST", INSTALLED, Some(install)), None);
        (more, far)
    }

    /// Nothing was told that no test has read.
    pub fn has_told_all(&mut self) {
        assert_eq!(self.notices.try_recv().ok(), None);
    }

    pub fn is_quiet(&self) -> bool {
        let r = self.send("GET", JOBS, None);
        assert_eq!(r.status, 200, "{}", r.body);
        let now = r.json();
        let mut jobs = now["jobs"].as_array().unwrap().iter();
        let mut checks = now["checks"].as_array().unwrap().iter();
        jobs.all(|job| job["state"] == "failed") && checks.all(|check| check["checking"] == false)
    }

    /// Has the core look at the agents, and for what is due, at least twice more.
    pub fn let_it_look(&self) {
        let looks = || {
            let calls = self.fake.calls();
            calls.iter().filter(|call| *call == "claude list").count()
        };
        let before = looks();
        wait_until("some looks", || looks() >= before + 3);
    }

    /// How often `call` was made.
    pub fn count(&self, call: &str) -> usize {
        let calls = self.fake.calls();
        calls.iter().filter(|there| *there == call).count()
    }

    /// What is still to be done: the agent's number, the plugin, whether it is to be on, the
    /// marketplace of the user's own copy that is to go, and why it failed.
    pub fn left(&self) -> Vec<String> {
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
    pub fn has_left(&self, expected: &[&str]) {
        eventually(Duration::from_secs(30), "the agents", || {
            self.left() == expected && self.is_quiet()
        });
    }

    /// Every job that is there by kind and plugin.
    pub fn jobs(&self) -> Vec<String> {
        let jobs = jobs(&self.c, &self.cookie).into_iter();
        let text = |job: Value| format!("{} {}", job["kind"], job["plugin"]).replace('"', "");
        jobs.map(text).collect()
    }
}
