#![cfg(feature = "testing")]

mod common;

use common::machines::browser;
use common::plugins::{
    FakePlugins, INSTALLED, MARKETPLACES, Repo, SKILL, VIA, add, assert_error,
    core_with_agents_and, ended, list, row, started,
};
use common::{JSON, Resp, TestCore, sign_in};
use serde_json::{Value, json};

struct Hub {
    c: TestCore,
    cookie: String,
    fake: FakePlugins,
}

impl Hub {
    fn new() -> Hub {
        let turn_on = |c: &mut TestCore| c.hooks_mut().auto_updates = Some(true);
        let (c, cookie, fake, _) = core_with_agents_and(&["claude"], turn_on);
        Hub { c, cookie, fake }
    }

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

    fn list(&self) -> Value {
        list(&self.c, &self.cookie)
    }

    fn marketplaces(&self) -> Vec<Value> {
        let listed = self.list();
        let rows = listed["marketplaces"].as_array().unwrap().iter();
        rows.map(|row| row["autoUpdate"].clone()).collect()
    }

    fn plugin(&self, name: &str) -> Value {
        row(&self.list(), name)["autoUpdate"].clone()
    }

    fn count(&self, sql: &str) -> i64 {
        self.c.db().query_row(sql, [], |r| r.get(0)).unwrap()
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

    for path in &paths {
        let r = hub.c.req("PUT", path, &[token, VIA, JSON], Some(off));
        assert_eq!(r.status, 204, "{}", r.body);
    }
    assert_eq!(hub.marketplaces(), [false]);
    assert_eq!(hub.plugin("jira"), false);
}
