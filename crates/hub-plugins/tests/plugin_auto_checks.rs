//! Marketplaces and plugins that update themselves (PRD-67): their switches, and the checks every
//! hour. Marketplaces are Git repositories on this machine and the agents' plugins are in memory
//! (`common::plugins`); no real CLI and no real account is ever touched.

#![cfg(feature = "testing")]

mod common;

use std::fs;
use std::time::Duration;

use common::live::wait_until;
use common::machines::{browser, eventually};
use common::plugins::{
    CHECK, FakePlugins, INSTALLED, JOBS, MARKETPLACES, NotedGit, Repo, SKILL, VIA, add,
    assert_error, core_with_agents_and, ended, events, list, marketplaces, own, plugins_dir,
    refresh, row, sent, started,
};
use common::{JSON, Resp, START, TestCore, sign_in};
use hub_plugins::Hooks;
use serde_json::{Value, json};

const HOUR: i64 = 60 * 60;

/// A core with one agent and a [`NotedGit`].
struct Hub {
    c: TestCore,
    cookie: String,
    git: NotedGit,
    fake: FakePlugins,
    /// The agent's id.
    agent: String,
}

impl Hub {
    /// One that looks for what is due several times a second.
    fn new() -> Hub {
        Hub::with(|hooks| hooks.auto_updates = Some(true))
    }

    fn with(configure: impl FnOnce(&mut Hooks)) -> Hub {
        let mut git = None;
        let (c, cookie, fake, mut ids) = core_with_agents_and(&["claude"], |c| {
            let noted = NotedGit::new(c);
            let hooks = c.hooks_mut();
            hooks.git = Some(noted.path.clone());
            hooks.sync = Some(Duration::from_millis(200));
            configure(hooks);
            git = Some(noted);
        });
        Hub {
            c,
            cookie,
            git: git.unwrap(),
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

    /// Installs the plugin and has it not update itself: what is found for it stays to be seen.
    fn install_only(&self, marketplace: &str, plugin: &str) {
        self.install(marketplace, plugin);
        self.switch(&of_plugin(plugin), false);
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

    /// Moves the clock, and signs in again, as the browser is locked then.
    fn later(&mut self, secs: i64) {
        self.c.clock.advance(secs);
        self.cookie = sign_in(&self.c);
    }

    /// When each marketplace was last downloaded or found to be the newest, in seconds from the
    /// start.
    fn refreshed(&self) -> Vec<i64> {
        let rows = marketplaces(&self.c).into_iter();
        rows.map(|row| row["refreshed"].as_i64().unwrap() - START)
            .collect()
    }

    fn checks(&self) -> Value {
        let r = self.send("GET", JOBS, None);
        assert_eq!(r.status, 200, "{}", r.body);
        r.json()["checks"].clone()
    }

    /// Waits until nothing is checked any more; what could not be.
    fn when_checked(&self) -> Value {
        let mut now = Value::Null;
        eventually(Duration::from_secs(30), "the checks to end", || {
            now = self.checks();
            let mut all = now.as_array().unwrap().iter();
            all.all(|check| check["checking"] == false)
        });
        now
    }

    /// Waits for the check that has to come by itself now and noted `refreshed`, and for its end;
    /// what could not be checked.
    fn checked_at(&self, refreshed: &[i64]) -> Value {
        wait_until("the check", || self.refreshed() == refreshed);
        self.when_checked()
    }

    /// Asks for a check as opening the page does, and waits for it.
    fn open_page(&self) -> Value {
        let r = self.send("POST", CHECK, Some("{}"));
        assert_eq!(r.status, 202, "{}", r.body);
        self.when_checked()
    }

    /// Has the core look for what is due at least twice more.
    fn let_it_look(&self) {
        let looks = || {
            let calls = self.fake.calls();
            calls.iter().filter(|call| *call == "claude list").count()
        };
        let before = looks();
        wait_until("some looks", || looks() >= before + 3);
    }

    fn refresh(&self, id: &str) {
        let job = started(&refresh(&self.c, &self.cookie, id));
        assert_eq!(ended(&self.c, &self.cookie, &job), None);
        assert_eq!(self.when_checked(), json!([]));
    }

    fn update(&self, name: &str) -> Value {
        row(&self.list(), name)["update"].clone()
    }

    /// The marketplace `qa` with each of these plugins in a repository of its own, named after it;
    /// `more` is what is in its `source` besides the address.
    fn far_market(&self, plugins: &[(&str, &Repo, Value)]) -> Repo {
        let entry = |(name, repo, more): &(&str, &Repo, Value)| {
            let mut source = json!({ "source": "url", "url": repo.url() });
            let fields = source.as_object_mut().unwrap();
            fields.extend(more.as_object().unwrap().clone());
            json!({ "name": name, "source": source })
        };
        let entries: Vec<Value> = plugins.iter().map(entry).collect();
        let offered = json!({ "name": "qa", "plugins": entries });
        Repo::market(&self.c, "qa", &offered, &[])
    }

    fn far(&self, name: &str) -> Repo {
        Repo::new(&self.c, name, &[("skills/a/SKILL.md", SKILL)])
    }

    /// Every row of what was found in plugins kept elsewhere.
    fn found(&self) -> Vec<String> {
        let db = self.c.db();
        let sql = "SELECT marketplace_id || plugin || commit_id || result FROM plugin_checks
                   ORDER BY 1";
        let mut rows = db.prepare(sql).unwrap();
        let rows = rows.query_map([], |r| r.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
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

const VERSION_2: (&str, &str) = (".claude-plugin/plugin.json", r#"{"version":"2.0.0"}"#);

#[test]
fn nothing_is_downloaded_when_nothing_changed() {
    let mut hub = Hub::new();
    let far = hub.far("far");
    let repo = hub.far_market(&[("far", &far, json!({}))]);
    let id = hub.add(&repo);
    hub.install_only(&id, "far");
    far.commit(&[VERSION_2]);
    hub.refresh(&id);
    assert_eq!(hub.update("far")["version"], "2.0.0");
    let found = hub.found();
    let mark = plugins_dir(&hub.c, "marketplaces").join(&id).join("mark");
    fs::write(&mark, "").unwrap();
    let downloads = |hub: &Hub| (hub.git.downloads("qa"), hub.git.downloads("far"));
    assert_eq!(downloads(&hub), (2, 2));

    hub.later(HOUR);
    wait_until("the check", || {
        assert_eq!(hub.update("far")["version"], "2.0.0");
        hub.refreshed() == [HOUR]
    });
    assert_eq!(hub.when_checked(), json!([]));
    assert_eq!(hub.update("far")["version"], "2.0.0");
    assert_eq!(downloads(&hub), (2, 2));
    assert_eq!(hub.found(), found);
    assert!(mark.exists());
    hub.let_it_look();
    assert_eq!(hub.git.asks("qa"), 1);
}

#[test]
fn an_hour_later_the_newer_one_is_there() {
    let mut hub = Hub::new();
    let repo = hub.market("qa", &["jira"]);
    let id = hub.add(&repo);
    hub.install_only(&id, "jira");
    let commit = repo.commit(&[(&format!("jira/{}", VERSION_2.0), VERSION_2.1)]);
    hub.c.clock.advance(HOUR);
    wait_until("the check", || hub.refreshed() == [HOUR]);
    assert_eq!(marketplaces(&hub.c)[0]["commit"], commit);
    hub.cookie = sign_in(&hub.c);
    assert_eq!(hub.update("jira")["version"], "2.0.0");
    assert_eq!((hub.git.asks("qa"), hub.git.downloads("qa")), (1, 2));
}

#[test]
fn one_that_is_off_is_left_alone() {
    let mut hub = Hub::new();
    hub.add(&hub.market("one", &[]));
    let off = hub.add(&hub.market("two", &[]));
    hub.switch(&of_marketplace(&off), false);
    let runs = |hub: &Hub| {
        let mut runs = hub.git.runs();
        runs.retain(|run| run.contains("/repos/two"));
        runs.len()
    };
    let before = runs(&hub);
    hub.later(HOUR);
    assert_eq!(hub.checked_at(&[HOUR, 0]), json!([]));
    assert_eq!(hub.git.asks("one"), 1);
    assert_eq!(runs(&hub), before);

    hub.later(23 * HOUR + 1);
    let day = 24 * HOUR + 1;
    assert_eq!(hub.checked_at(&[day, 0]), json!([]));
    assert_eq!(runs(&hub), before);
    assert_eq!(hub.open_page(), json!([]));
    assert_eq!(hub.refreshed(), [day, day]);
    assert_eq!((hub.git.asks("two"), hub.git.downloads("two")), (0, 2));
    assert_eq!(hub.git.downloads("one"), 1);
}

#[test]
fn they_are_checked_together() {
    let mut hub = Hub::new();
    hub.add(&hub.market("one", &[]));
    hub.later(HOUR / 2);
    hub.add(&hub.market("two", &[]));
    assert_eq!(hub.refreshed(), [0, HOUR / 2]);
    hub.later(HOUR / 2);
    assert_eq!(hub.checked_at(&[HOUR, HOUR]), json!([]));
    assert_eq!((hub.git.asks("one"), hub.git.asks("two")), (1, 1));
}

#[test]
fn what_was_missed_is_made_up_once() {
    let mut hub = Hub::new();
    hub.add(&hub.market("one", &[]));
    hub.add(&hub.market("two", &["jira"]));
    let id = marketplaces(&hub.c)[1]["id"].as_str().unwrap().to_string();
    hub.install(&id, "jira");
    hub.c.stop();
    hub.c.clock.advance(5 * HOUR);
    hub.restart();
    assert_eq!(hub.checked_at(&[5 * HOUR, 5 * HOUR]), json!([]));
    hub.let_it_look();
    assert_eq!((hub.git.asks("one"), hub.git.asks("two")), (1, 1));
}

#[test]
fn a_check_that_fails_is_tried_again_in_an_hour() {
    let mut hub = Hub::new();
    let repo = hub.market("qa", &["jira"]);
    let id = hub.add(&repo);
    let before = marketplaces(&hub.c);
    let away = repo.dir.with_extension("away");
    fs::rename(&repo.dir, &away).unwrap();

    hub.later(HOUR);
    let mut failed = Value::Null;
    wait_until("the check to fail", || {
        failed = hub.checks();
        failed[0]["error"].is_string() && failed[0]["checking"] == false
    });
    assert_eq!(failed[0]["marketplace"], id.as_str());
    assert_eq!(marketplaces(&hub.c), before);
    assert_eq!(row(&hub.list(), "jira")["install"], "yes");
    assert_eq!((hub.git.asks("qa"), hub.git.downloads("qa")), (1, 1));

    // The time it worked at tells that it was not tried before.
    fs::rename(&away, &repo.dir).unwrap();
    hub.later(HOUR - 1);
    assert_eq!(hub.checks(), failed);
    hub.later(1);
    assert_eq!(hub.checked_at(&[2 * HOUR]), json!([]));
    assert_eq!((hub.git.asks("qa"), hub.git.downloads("qa")), (2, 1));
}

#[test]
fn plugins_kept_elsewhere_are_looked_at_every_time() {
    let mut hub = Hub::new();
    let [near, away, fixed] = ["near", "away", "fixed"].map(|name| hub.far(name));
    let sha = fixed.commit(&[("x.md", "x")]);
    fixed.commit(&[("x.md", "newer")]);
    let repo = hub.far_market(&[
        ("near", &near, json!({})),
        ("away", &away, json!({})),
        ("fixed", &fixed, json!({ "sha": sha })),
    ]);
    let id = hub.add(&repo);
    hub.install_only(&id, "near");
    hub.install_only(&id, "fixed");
    let of = |hub: &Hub, name: &str| (hub.git.asks(name), hub.git.downloads(name));

    // Nothing new.
    hub.later(HOUR);
    assert_eq!(hub.checked_at(&[HOUR]), json!([]));
    assert_eq!(of(&hub, "near"), (1, 1));
    assert_eq!(hub.update("near"), Value::Null);

    // Only the plugin has something new, and then nothing.
    near.commit(&[VERSION_2]);
    for hour in [2, 3] {
        hub.later(HOUR);
        assert_eq!(hub.checked_at(&[hour * HOUR]), json!([]));
        assert_eq!(of(&hub, "qa"), (hour as usize, 1));
        assert_eq!(of(&hub, "near"), (hour as usize, 2));
        assert_eq!(hub.update("near")["version"], "2.0.0");
    }

    // Only the marketplace has.
    repo.commit(&[("README.md", "x")]);
    hub.later(HOUR);
    assert_eq!(hub.checked_at(&[4 * HOUR]), json!([]));
    assert_eq!(of(&hub, "qa"), (4, 2));
    assert_eq!(of(&hub, "near"), (4, 2));
    assert_eq!(hub.update("near")["version"], "2.0.0");

    assert_eq!(of(&hub, "away"), (0, 0));
    assert_eq!(of(&hub, "fixed"), (0, 1));
    assert_eq!(hub.update("fixed"), Value::Null);
    assert_eq!(row(&hub.list(), "fixed")["install"], "yes");
}

#[test]
fn a_plugin_elsewhere_that_failed_is_tried_every_time() {
    let mut hub = Hub::new();
    let far = hub.far("far");
    let id = hub.add(&hub.far_market(&[("far", &far, json!({}))]));
    hub.install(&id, "far");
    let error = |hub: &Hub| row(&hub.list(), "far")["updateError"].clone();
    let gone = far.dir.with_extension("away");
    fs::rename(&far.dir, &gone).unwrap();
    hub.later(HOUR);
    // The marketplace itself is fine.
    assert_eq!(hub.checked_at(&[HOUR]), json!([]));
    assert!(error(&hub).is_string());

    fs::rename(&gone, &far.dir).unwrap();
    hub.later(HOUR);
    assert_eq!(hub.checked_at(&[2 * HOUR]), json!([]));
    assert_eq!(error(&hub), Value::Null);
    assert_eq!((hub.git.asks("far"), hub.git.downloads("far")), (2, 1));
}

#[test]
fn a_folder_that_is_gone_is_downloaded_again() {
    let mut hub = Hub::new();
    let id = hub.add(&hub.market("qa", &["jira"]));
    let folder = plugins_dir(&hub.c, "marketplaces").join(&id);
    fs::remove_dir_all(&folder).unwrap();
    hub.later(HOUR);
    assert_eq!(hub.checked_at(&[HOUR]), json!([]));
    assert!(folder.join(".claude-plugin/marketplace.json").exists());
    assert_eq!((hub.git.asks("qa"), hub.git.downloads("qa")), (1, 2));
    assert_eq!(row(&hub.list(), "jira")["install"], "yes");
}

#[test]
fn a_refresh_while_it_is_asked_counts() {
    let mut hub = Hub::new();
    let repo = hub.market("qa", &[]);
    let id = hub.add(&repo);
    hub.git.hold_only("ls-remote");
    hub.later(HOUR);
    wait_until("the question", || hub.git.asks("qa") == 1);
    hub.git.let_new_ones_run();
    let commit = repo.commit(&[("README.md", "refreshed")]);
    let job = started(&refresh(&hub.c, &hub.cookie, &id));
    assert_eq!(ended(&hub.c, &hub.cookie, &job), None);
    repo.commit(&[("README.md", "newer")]);
    hub.git.go();
    assert_eq!(hub.when_checked(), json!([]));
    assert_eq!(marketplaces(&hub.c)[0]["commit"], commit);
}

#[test]
fn turning_one_on_checks_what_is_due() {
    // Nothing but the switch starts a check.
    let mut hub = Hub::with(|hooks| {
        hooks.auto_updates = Some(true);
        hooks.sync = Some(Duration::from_secs(60 * 60));
    });
    let id = hub.add(&hub.market("qa", &[]));
    let path = of_marketplace(&id);
    hub.switch(&path, false);
    hub.later(HOUR - 1);
    hub.switch(&path, true);
    // It is in the list before the request is answered.
    assert_eq!(hub.checks(), json!([]));
    hub.switch(&path, false);
    hub.later(1);
    hub.git.hold();
    hub.switch(&path, true);
    let checking = json!([{ "marketplace": id, "checking": true, "error": null }]);
    assert_eq!(hub.checks(), checking);
    hub.git.go();
    assert_eq!(hub.checked_at(&[HOUR]), json!([]));
    assert_eq!((hub.git.asks("qa"), hub.git.downloads("qa")), (1, 1));
}

#[test]
fn nothing_goes_on_by_itself_when_off() {
    let mut hub = Hub::with(|hooks| hooks.auto_updates = Some(false));
    let id = hub.add(&hub.market("qa", &["jira"]));
    hub.install(&id, "jira");
    hub.later(HOUR);
    let runs = hub.git.runs();
    for path in [of_marketplace(&id), of_plugin("jira")] {
        hub.switch(&path, false);
        hub.switch(&path, true);
        assert_eq!(hub.checks(), json!([]));
        hub.switch(&path, false);
    }
    assert_eq!(hub.marketplaces(), [false]);
    assert_eq!(hub.plugin("jira"), false);
    hub.switch(&of_marketplace(&id), true);
    hub.let_it_look();
    assert_eq!(hub.checks(), json!([]));
    assert_eq!(hub.git.runs(), runs);
    assert_eq!(hub.refreshed(), [0]);
}
