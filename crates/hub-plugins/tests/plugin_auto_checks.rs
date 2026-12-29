//! Marketplaces and plugins that update themselves (PRD-67): their switches, and the checks every
//! hour. Marketplaces are Git repositories on this machine and the agents' plugins are in memory
//! (`common::plugins`); no real CLI and no real account is ever touched.

#![cfg(feature = "testing")]

mod common;

use common::machines::browser;
use common::plugins::{
    FakePlugins, INSTALLED, MARKETPLACES, Repo, SKILL, VIA, add, assert_error, core_with_agents,
    ended, events, list, own, row, sent, started,
};
use common::{JSON, Resp, TestCore, sign_in};
use serde_json::{Value, json};

/// A core with one agent.
struct Hub {
    c: TestCore,
    cookie: String,
    fake: FakePlugins,
    /// The agent's id.
    agent: String,
}

impl Hub {
    fn new() -> Hub {
        let (c, cookie, fake, mut ids) = core_with_agents(&["claude"]);
        Hub {
            c,
            cookie,
            fake,
            agent: ids.remove(0),
        }
    }

    /// The marketplace `name` with these plugins, each with one skill.
    fn market(&self, name: &str, plugins: &[&str]) -> Repo {
        let path = |plugin: &&str| format!("{plugin}/skills/a/SKILL.md");
        let files: Vec<String> = plugins.iter().map(path).collect();
        let files: Vec<(&str, &str)> = files.iter().map(|path| (&**path, SKILL)).collect();
        let entry = |plugin: &&str| json!({ "name": plugin, "source": format!("./{plugin}") });
        let entries: Vec<Value> = plugins.iter().map(entry).collect();
        let offered = json!({ "name": name, "plugins": entries });
        Repo::market(&self.c, name, &offered, &files)
    }

    fn add(&self, repo: &Repo) -> String {
        add(&self.c, &self.cookie, &repo.url())
    }

    fn send(&self, method: &str, path: &str, body: Option<&str>) -> Resp {
        browser(&self.c, &self.cookie, method, path, body)
    }

    /// How the job failed that this request starts, or `None` when it worked.
    fn run(&self, method: &str, path: &str, body: Option<Value>) -> Option<Value> {
        let body = body.map(|body| body.to_string());
        let job = started(&self.send(method, path, body.as_deref()));
        ended(&self.c, &self.cookie, &job)
    }

    fn install(&self, marketplace: &str, plugin: &str) {
        let body = json!({ "marketplace": marketplace, "plugin": plugin });
        assert_eq!(self.run("POST", INSTALLED, Some(body)), None, "{plugin}");
    }

    fn uninstall(&self, plugin: &str) -> Option<Value> {
        self.run("DELETE", &format!("{INSTALLED}/{plugin}"), None)
    }

    fn switch(&self, path: &str, on: bool) {
        let r = self.send("PUT", path, Some(&json!({ "on": on }).to_string()));
        assert_eq!((r.status, r.body.as_str()), (204, ""));
    }

    fn list(&self) -> Value {
        list(&self.c, &self.cookie)
    }

    /// Whether each marketplace updates itself.
    fn marketplaces(&self) -> Vec<Value> {
        let listed = self.list();
        let rows = listed["marketplaces"].as_array().unwrap().iter();
        rows.map(|row| row["autoUpdate"].clone()).collect()
    }

    /// Whether the plugin updates itself.
    fn plugin(&self, name: &str) -> Value {
        row(&self.list(), name)["autoUpdate"].clone()
    }

    fn count(&self, sql: &str) -> i64 {
        self.c.db().query_row(sql, [], |r| r.get(0)).unwrap()
    }

    fn restart(&mut self) {
        self.c.restart();
        self.cookie = sign_in(&self.c);
    }
}

fn of_marketplace(id: &str) -> String {
    format!("{MARKETPLACES}/{id}/auto-update")
}

fn of_plugin(name: &str) -> String {
    format!("{INSTALLED}/{name}/auto-update")
}

const ROWS: &str = "SELECT count(*) FROM plugin_auto";

#[test]
fn switches_stay_as_they_are_set() {
    let mut hub = Hub::new();
    let one = hub.add(&hub.market("one", &["jira", "wiki"]));
    hub.add(&hub.market("two", &[]));
    hub.install(&one, "jira");
    hub.install(&one, "wiki");
    assert_eq!(hub.marketplaces(), [true, true]);

    hub.switch(&of_marketplace(&one), false);
    hub.switch(&of_plugin("JIRA"), false);
    for _ in 0..2 {
        assert_eq!(hub.marketplaces(), [false, true]);
        assert_eq!(hub.plugin("jira"), false);
        assert_eq!(hub.plugin("wiki"), true);
        hub.restart();
    }

    hub.switch(&of_marketplace(&one), true);
    hub.switch(&of_plugin("jira"), true);
    assert_eq!(hub.marketplaces(), [true, true]);
    assert_eq!(hub.plugin("jira"), true);
}

#[test]
fn the_same_switch_again_does_nothing() {
    let hub = Hub::new();
    let id = hub.add(&hub.market("qa", &["jira"]));
    hub.install(&id, "jira");
    let mut socket = events(&hub.c);
    sent(&hub.c, &mut socket);
    for path in [of_marketplace(&id), of_plugin("jira")] {
        for on in [false, true] {
            hub.switch(&path, on);
            hub.switch(&path, on);
            let mut told = sent(&hub.c, &mut socket);
            told.retain(|e| e["type"] == "plugins.changed");
            let told: Vec<&Value> = told.iter().map(|e| &e["data"]).collect();
            assert_eq!(told, [&json!({ "done": true })], "{path} {on}");
        }
    }
}

#[test]
fn switches_that_are_refused() {
    let hub = Hub::new();
    let id = hub.add(&hub.market("qa", &["jira", "wiki", "away"]));
    hub.install(&id, "jira");
    hub.install(&id, "wiki");
    hub.fake.fail("claude", "remove", "no");
    assert!(hub.uninstall("wiki").is_some());
    let paths = [of_marketplace(&id), of_plugin("jira")];
    let off = r#"{"on":false}"#;

    for path in &paths {
        for body in [r#"{"on":"x"}"#, r#"{"on":null}"#, "{}", "[]", "1", "x"] {
            assert_error(&hub.send("PUT", path, Some(body)), 400, "BAD_REQUEST");
        }
    }
    for path in [
        of_marketplace("01NONE"),
        of_plugin("none"),
        of_plugin("away"),
    ] {
        assert_error(&hub.send("PUT", &path, Some(off)), 404, "NOT_FOUND");
    }
    let removing = hub.send("PUT", &of_plugin("wiki"), Some(off));
    assert_error(&removing, 409, "PLUGIN_REMOVING");

    let locked = sign_in(&hub.c);
    let r = browser(&hub.c, &locked, "POST", "/api/lock", Some("{}"));
    assert_eq!(r.status, 204, "{}", r.body);
    let bearer = hub.c.bearer();
    let token = ("Authorization", bearer.as_str());
    for path in &paths {
        let send = |auth: &[(&str, &str)]| {
            let headers = [auth, &[JSON]].concat();
            hub.c.req("PUT", path, &headers, Some(off))
        };
        assert_error(&send(&[]), 401, "UNAUTHORIZED");
        assert_error(&send(&[token]), 403, "BROWSER_ONLY");
        assert_error(&send(&[("Cookie", &locked)]), 423, "LOCKED");
    }
    assert_eq!(hub.marketplaces(), [true]);
    assert_eq!(hub.plugin("jira"), true);
    assert_eq!(hub.count(ROWS), 0);

    // From a browser at another machine.
    for path in &paths {
        let r = hub.c.req("PUT", path, &[token, VIA, JSON], Some(off));
        assert_eq!(r.status, 204, "{}", r.body);
    }
    assert_eq!(hub.marketplaces(), [false]);
    assert_eq!(hub.plugin("jira"), false);
}

#[test]
fn installing_again_turns_it_on() {
    let hub = Hub::new();
    let id = hub.add(&hub.market("qa", &["jira"]));
    hub.install(&id, "jira");
    hub.switch(&of_plugin("jira"), false);
    assert_eq!(hub.count(ROWS), 1);
    assert_eq!(hub.uninstall("jira"), None);
    assert_eq!(hub.count(ROWS), 0);
    assert_eq!(hub.plugin("jira"), Value::Null);
    hub.install(&id, "jira");
    assert_eq!(hub.plugin("jira"), true);
}

#[test]
fn keeping_one_that_was_going_keeps_its_switch() {
    let hub = Hub::new();
    let id = hub.add(&hub.market("qa", &["jira"]));
    hub.install(&id, "jira");
    hub.switch(&of_plugin("jira"), false);
    hub.fake.fail("claude", "remove", "no");
    assert!(hub.uninstall("jira").is_some());
    hub.fake.mend("claude", "remove");
    hub.install(&id, "jira");
    assert_eq!(row(&hub.list(), "jira")["removing"], Value::Null);
    assert_eq!(hub.plugin("jira"), false);
}

#[test]
fn moving_one_to_the_hub_turns_it_on() {
    let hub = Hub::new();
    let id = hub.add(&hub.market("qa", &["jira"]));
    let left = "INSERT INTO plugin_auto (plugin, is_on) VALUES ('JIRA', 0)";
    hub.c.db().execute(left, []).unwrap();
    hub.fake
        .put("claude", own("jira", Some("qa"), "1.0.0", true));
    let body = json!({ "marketplace": id, "plugin": "jira", "agents": [hub.agent] });
    assert_eq!(hub.run("POST", "/api/plugins/move", Some(body)), None);
    assert_eq!(hub.plugin("jira"), true);
}
