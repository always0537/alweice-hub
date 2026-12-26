//! Updating installed plugins in every agent (PRD-55). Marketplaces are Git repositories on this
//! machine and the agents' plugins are in memory (`common::plugins`); no real CLI and no real
//! account is ever touched.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use common::live::wait_until;
use common::machines::{browser, connect_to, eventually, with_token};
use common::plugins::{
    FakePlugins, INSTALLED, NotedGit, Repo, SKILL, add, agent, assert_error, core,
    core_with_agents, core_with_agents_and, ended, found, gate, install as put_in_store, job, jobs,
    list, marketplaces, names_in, plugins_dir, refresh, row, started, states, store, waiting_git,
    write,
};
use common::{Resp, TestCore, sign_in};
use hub_agent::plugins::{Found, Marker};
use serde_json::{Value, json};

const MCP: &str = r#"{"mcpServers":{"odd":{"command":"x"}}}"#;

/// A marketplace called `qa` offering each of `plugins` from the folder of its name.
fn offering(plugins: &[&str]) -> Value {
    let plugin = |name: &&str| json!({ "name": name, "source": format!("./{name}") });
    let plugins: Vec<Value> = plugins.iter().map(plugin).collect();
    json!({ "name": "qa", "plugins": plugins })
}

/// Installs the plugin, which works.
fn install(c: &TestCore, cookie: &str, marketplace: &str, plugin: &str) {
    let body = json!({ "marketplace": marketplace, "plugin": plugin }).to_string();
    let id = started(&browser(c, cookie, "POST", INSTALLED, Some(&body)));
    assert_eq!(ended(c, cookie, &id), None, "{plugin}");
}

/// Removes the plugin; how that failed.
fn uninstall(c: &TestCore, cookie: &str, plugin: &str) -> Option<Value> {
    let r = browser(c, cookie, "DELETE", &format!("{INSTALLED}/{plugin}"), None);
    ended(c, cookie, &started(&r))
}

/// Notes that the plugin is still to be turned on or off in the agent.
fn put_pending(c: &TestCore, agent: &str, plugin: &str, on: bool) {
    c.db()
        .execute(
            "INSERT INTO plugin_pending (agent_id, plugin, is_on, own, had_ours, error)
             VALUES (?1, ?2, ?3, NULL, 1, NULL)",
            (agent, plugin, on),
        )
        .unwrap();
}

/// What is still to be done, as `agent plugin is_on`.
fn pending(c: &TestCore) -> Vec<String> {
    let db = c.db();
    let mut rows = db
        .prepare("SELECT agent_id || ' ' || plugin || ' ' || is_on FROM plugin_pending ORDER BY 1")
        .unwrap();
    let rows = rows.query_map([], |r| r.get(0)).unwrap();
    rows.map(Result::unwrap).collect()
}

fn post(c: &TestCore, cookie: &str, path: &str) -> Resp {
    browser(
        c,
        cookie,
        "POST",
        &format!("{INSTALLED}/{path}"),
        Some("{}"),
    )
}

/// Asks for an update of the plugin; how that failed.
fn update(c: &TestCore, cookie: &str, plugin: &str) -> Option<Value> {
    let id = started(&post(c, cookie, &format!("{plugin}/update")));
    ended(c, cookie, &id)
}

fn switch(c: &TestCore, cookie: &str, plugin: &str, agent: &str, on: bool) {
    let path = format!("{INSTALLED}/{plugin}/agents/{agent}");
    let body = json!({ "on": on }).to_string();
    let id = started(&browser(c, cookie, "PUT", &path, Some(&body)));
    assert_eq!(ended(c, cookie, &id), None);
}

/// Three agents, `A` to `C`: one that keeps no copy, one where a copy that is installed is on,
/// and one with folders and without off. `jira` 1 is installed in all of them.
struct Hub {
    c: TestCore,
    cookie: String,
    fake: FakePlugins,
    ids: Vec<String>,
    repo: Repo,
    market: String,
    version: usize,
}

const KINDS: [&str; 3] = ["claude", "codex", "agy"];

impl Hub {
    fn new() -> Hub {
        let (c, cookie, fake, ids) = core_with_agents(&KINDS);
        fake.turn_on_copies("codex");
        fake.have_one_per_name("agy");
        let repo = Repo::market(&c, "qa", &offering(&["jira"]), &[]);
        let mut hub = Hub {
            c,
            cookie,
            fake,
            ids,
            repo,
            market: String::new(),
            version: 0,
        };
        hub.commit(&[]);
        hub.market = add(&hub.c, &hub.cookie, &hub.repo.url());
        install(&hub.c, &hub.cookie, &hub.market, "jira");
        hub
    }

    fn commit(&mut self, more: &[(&str, &str)]) {
        self.version += 1;
        let manifest = json!({ "version": format!("{}.0.0", self.version) }).to_string();
        let skill = format!("{SKILL}{}", self.version);
        let mut files = vec![
            ("jira/.claude-plugin/plugin.json", manifest.as_str()),
            ("jira/skills/a/SKILL.md", skill.as_str()),
        ];
        files.extend(more);
        self.repo.commit(&files);
    }

    /// The marketplace has another version now, with these files too.
    fn offer_newer(&mut self, more: &[(&str, &str)]) {
        self.commit(more);
        let job = started(&refresh(&self.c, &self.cookie, &self.market));
        assert_eq!(ended(&self.c, &self.cookie, &job), None);
    }

    fn restart(&mut self) {
        self.c.restart();
        self.cookie = sign_in(&self.c);
    }

    fn switch(&self, agent: usize, on: bool) {
        switch(&self.c, &self.cookie, "jira", &self.ids[agent], on);
    }

    fn update(&self) -> Option<Value> {
        update(&self.c, &self.cookie, "jira")
    }

    /// Tries the agent again; how that failed.
    fn settle(&self, agent: usize) -> Option<Value> {
        let path = format!("jira/agents/{}/settle", self.ids[agent]);
        ended(
            &self.c,
            &self.cookie,
            &started(&post(&self.c, &self.cookie, &path)),
        )
    }

    fn states(&self) -> Vec<String> {
        states(&list(&self.c, &self.cookie), "jira")
    }

    /// `field` of each agent in the row of the plugin.
    fn shown(&self, field: &str) -> Vec<Value> {
        let row = row(&list(&self.c, &self.cookie), "jira");
        let agents = row["agents"].as_array().unwrap().iter();
        agents.map(|agent| agent[field].clone()).collect()
    }

    fn packed(&self) -> Marker {
        Marker::read(&store(&self.c).join("plugins/jira")).unwrap()
    }

    /// The version of the skill in the store.
    fn in_store(&self) -> String {
        let skill = store(&self.c).join("plugins/jira/skills/a/SKILL.md");
        let text = fs::read_to_string(skill).unwrap();
        text.strip_prefix(SKILL).unwrap().to_string()
    }

    /// Whether the copy of `kind` is what the store holds, and whether it is on; `None` without
    /// one.
    fn copy(&self, kind: &str) -> Option<(bool, bool)> {
        let plugins = self.fake.plugins(kind);
        let own = plugins.iter().find(|p| p.name == "jira" && p.ours)?;
        Some((own.packed == Some(self.packed()), own.enabled))
    }

    /// The folder of the projects that have it on.
    fn folder(&self) -> PathBuf {
        plugins_dir(&self.c, "projects/on/jira/.agents/plugins/jira")
    }

    fn has_new_folder(&self) -> bool {
        Marker::read(&self.folder()) == Some(self.packed())
    }

    /// Every call that changed an agent since the first `before` calls.
    fn changes(&self, before: usize) -> Vec<String> {
        let mut calls = self.fake.calls().split_off(before);
        calls.retain(|call| !call.ends_with(" list"));
        calls
    }

    fn pending(&self) -> Vec<String> {
        pending(&self.c)
    }

    /// The reason kept for the agent.
    fn why(&self, agent: usize) -> Option<String> {
        let sql = "SELECT error FROM plugin_pending WHERE agent_id = ?1";
        let id = &self.ids[agent];
        self.c.db().query_row(sql, [id], |r| r.get(0)).unwrap()
    }
}

fn failures(failed: &Option<Value>) -> &Value {
    let failed = failed.as_ref().unwrap();
    assert_eq!(failed["error"]["code"], "AGENTS_FAILED", "{failed}");
    &failed["failures"]
}

#[test]
fn a_restart_puts_the_store_right() {
    let (mut c, _) = core();
    for name in ["jira", "anc"] {
        put_in_store(&c, "01GONE", name, &[("skills/a/SKILL.md", SKILL)]);
    }
    let store = store(&c);
    fs::rename(store.join("plugins/jira"), store.join(".old-jira")).unwrap();
    write(&store, ".old-anc/skills/a/SKILL.md", "old");
    c.restart();
    let cookie = sign_in(&c);
    let listed = list(&c, &cookie);
    for name in ["jira", "anc"] {
        assert_eq!(row(&listed, name)["installed"], true, "{name}");
        let text = fs::read_to_string(store.join("plugins").join(name).join("skills/a/SKILL.md"));
        assert_eq!(text.unwrap(), SKILL, "{name}");
    }
    assert_eq!(names_in(&store), [".claude-plugin", "plugins"]);
}

#[test]
fn removing_a_plugin_forgets_what_was_left() {
    let (c, cookie, fake, ids) = core_with_agents(&["claude", "codex"]);
    let files = [
        ("jira/skills/a/SKILL.md", SKILL),
        ("anc/skills/a/SKILL.md", SKILL),
    ];
    let repo = Repo::market(&c, "qa", &offering(&["jira", "anc"]), &files);
    let market = add(&c, &cookie, &repo.url());
    put_pending(&c, &ids[0], "Jira", false);
    put_pending(&c, &ids[0], "anc", false);
    let other = format!("{} anc 0", ids[0]);
    install(&c, &cookie, &market, "jira");
    assert_eq!(pending(&c), [other.as_str()]);

    put_pending(&c, &ids[0], "jira", true);
    put_pending(&c, &ids[1], "JIRA", false);
    let before = pending(&c);
    fake.fail("codex", "remove", "codex said no");
    assert!(uninstall(&c, &cookie, "jira").is_some());
    assert_eq!(pending(&c), before);
    fake.mend("codex", "remove");
    assert_eq!(uninstall(&c, &cookie, "jira"), None);
    assert_eq!(pending(&c), [other.as_str()]);
}

#[test]
fn updates_every_agent() {
    let mut hub = Hub::new();
    assert_eq!(hub.copy("codex"), Some((true, true)));
    hub.offer_newer(&[]);
    let calls = hub.fake.calls().len();
    let id = started(&post(&hub.c, &hub.cookie, "JIRA/update"));
    assert_eq!(ended(&hub.c, &hub.cookie, &id), None);

    assert_eq!(hub.in_store(), "2");
    let packed = hub.packed();
    assert_eq!(marketplaces(&hub.c)[0]["commit"], packed.commit.as_str());
    assert_eq!(
        (&*packed.plugin, &packed.marketplace),
        ("jira", &hub.market)
    );
    assert_eq!(hub.copy("codex"), Some((true, true)));
    assert_eq!(hub.copy("agy"), Some((true, true)));
    assert!(hub.has_new_folder());
    assert_eq!(
        hub.changes(calls),
        [
            "codex install_copy jira",
            "codex set_on jira true",
            "agy convert jira",
            "agy install_copy jira",
            "agy set_on jira true",
        ]
    );
    assert!(hub.pending().is_empty());
    let listed = list(&hub.c, &hub.cookie);
    assert_eq!(states(&listed, "jira"), ["on", "on", "on"]);
    let row = row(&listed, "jira");
    assert_eq!(row["update"], Value::Null);
    assert_eq!(row["version"], "2.0.0");
    assert_eq!(names_in(&store(&hub.c)), [".claude-plugin", "plugins"]);
    assert!(names_in(&plugins_dir(&hub.c, "work")).is_empty());
}

#[test]
fn what_was_off_stays_off() {
    let mut hub = Hub::new();
    hub.switch(0, false);
    hub.switch(1, false);
    let set = "INSERT INTO project_plugins (agent_id, project_key, plugin, is_on)
               VALUES (?1, ?2, 'jira', ?3)";
    for (agent, on) in [(0, true), (1, true), (2, false)] {
        hub.c.db().execute(set, (&hub.ids[agent], "p", on)).unwrap();
    }
    let rows = |hub: &Hub| -> String {
        let sql = "SELECT group_concat(agent_id || project_key || plugin || is_on, ' ')
                   FROM (SELECT * FROM project_plugins ORDER BY agent_id)";
        hub.c.db().query_row(sql, [], |r| r.get(0)).unwrap()
    };
    let before = rows(&hub);
    hub.offer_newer(&[]);
    assert_eq!(hub.update(), None);
    assert_eq!(hub.in_store(), "2");
    assert_eq!(hub.states(), ["off", "off", "on"]);
    assert_eq!(hub.copy("codex"), Some((true, false)));
    assert_eq!(rows(&hub), before);
    assert!(hub.pending().is_empty());
}

#[test]
fn the_folders_are_updated_too() {
    let mut hub = Hub::new();
    hub.switch(2, false);
    assert_eq!(hub.copy("agy"), None);
    hub.offer_newer(&[]);
    let calls = hub.fake.calls().len();
    assert_eq!(hub.update(), None);
    assert!(hub.has_new_folder());
    assert_eq!(hub.copy("agy"), None);
    let of_agy = |hub: &Hub| {
        let mut changes = hub.changes(calls);
        changes.retain(|call| call.starts_with("agy "));
        changes
    };
    assert_eq!(of_agy(&hub), ["agy convert jira"]);

    hub.switch(2, true);
    hub.offer_newer(&[]);
    assert!(hub.has_new_folder());
    assert_eq!(hub.update(), None);
    assert_eq!(hub.in_store(), "3");
    assert!(hub.has_new_folder());
    assert_eq!(hub.copy("agy"), Some((true, true)));

    // It cannot be made: the agent waits for it.
    hub.offer_newer(&[]);
    hub.fake.fail("agy", "convert", "agy cannot have it");
    let failed = hub.update();
    let expected = json!([{ "agent": hub.ids[2], "message": "agy cannot have it" }]);
    assert_eq!(failures(&failed), &expected);
    assert_eq!(hub.pending(), [format!("{} jira 1", hub.ids[2])]);
    assert_eq!(hub.why(2).as_deref(), Some("agy cannot have it"));
    assert_eq!(hub.copy("codex"), Some((true, true)));
}

/// `jira` in a repository of its own, installed in one agent, and a newer one that was found.
fn far_and_newer(configure: impl FnOnce(&mut TestCore)) -> (TestCore, String, FakePlugins, Repo) {
    let (c, cookie, fake, _) = core_with_agents_and(&["codex"], configure);
    fake.turn_on_copies("codex");
    let far = Repo::new(&c, "far", &[("skills/a/SKILL.md", SKILL)]);
    let source = json!({ "source": "url", "url": far.url() });
    let offered = json!({ "name": "qa", "plugins": [{ "name": "jira", "source": source }] });
    let market = add(&c, &cookie, &Repo::market(&c, "qa", &offered, &[]).url());
    install(&c, &cookie, &market, "jira");
    far.commit(&[("skills/a/SKILL.md", "2")]);
    refresh_and_check(&c, &cookie, &market);
    assert_eq!(
        row(&list(&c, &cookie), "jira")["update"]["blocked"],
        Value::Null
    );
    (c, cookie, fake, far)
}

/// Downloads the marketplace again, and waits for the check of what is kept elsewhere.
fn refresh_and_check(c: &TestCore, cookie: &str, market: &str) {
    let job = started(&refresh(c, cookie, market));
    assert_eq!(ended(c, cookie, &job), None);
    eventually(Duration::from_secs(30), "the check to end", || {
        let listed = list(c, cookie);
        let row = row(&listed, "jira");
        listed["checks"] == json!([]) && (!row["update"].is_null() || !row["updateError"].is_null())
    });
}

fn far_skill(c: &TestCore) -> String {
    fs::read_to_string(store(c).join("plugins/jira/skills/a/SKILL.md")).unwrap()
}

#[test]
fn updates_that_are_refused() {
    let (c, cookie, fake, _) = core_with_agents(&["claude"]);
    let far = Repo::new(&c, "far", &[("skills/a/SKILL.md", SKILL)]);
    let mut offered = offering(&["same", "gone", "hooked", "away"]);
    offered["plugins"][3]["source"] = json!({ "source": "url", "url": far.url() });
    let files = ["same", "gone", "hooked"].map(|name| format!("{name}/skills/a/SKILL.md"));
    let files = files.each_ref().map(|path| (path.as_str(), SKILL));
    let repo = Repo::market(&c, "qa", &offered, &files);
    let market = add(&c, &cookie, &repo.url());
    for name in ["same", "gone", "hooked", "away"] {
        install(&c, &cookie, &market, name);
    }
    offered["plugins"].as_array_mut().unwrap().remove(1);
    repo.commit(&[("gone/x.md", "x"), ("hooked/hooks/hooks.json", "{}")]);
    repo.offer(&offered);
    let job = started(&refresh(&c, &cookie, &market));
    assert_eq!(ended(&c, &cookie, &job), None);
    eventually(Duration::from_secs(30), "the check to end", || {
        let count = "SELECT count(*) FROM plugin_checks";
        let count: i64 = c.db().query_row(count, [], |r| r.get(0)).unwrap();
        count == 1 && list(&c, &cookie)["checks"] == json!([])
    });
    // As when nobody has looked yet.
    c.db().execute("DELETE FROM plugin_checks", []).unwrap();

    let calls = fake.calls();
    let no_update = "There is no update for this plugin.";
    for (name, status, code, message) in [
        ("none", 404, "NOT_FOUND", "Not found."),
        ("same", 409, "NO_UPDATE", no_update),
        ("gone", 409, "NO_UPDATE", no_update),
        ("away", 409, "NO_UPDATE", no_update),
        (
            "hooked",
            409,
            "CANT_INSTALL",
            "This plugin can't be installed.",
        ),
    ] {
        let r = post(&c, &cookie, &format!("{name}/update"));
        assert_error(&r, status, code);
        assert_eq!(r.json()["error"]["message"], message, "{name}");
    }
    for body in ["[]", "1", "{"] {
        let path = format!("{INSTALLED}/same/update");
        let r = browser(&c, &cookie, "POST", &path, Some(body));
        assert_error(&r, 400, "BAD_REQUEST");
    }
    assert!(jobs(&c, &cookie).is_empty());
    assert_eq!(fake.calls(), calls);
}

#[test]
fn an_update_is_a_job() {
    let mut hub = Hub::new();
    hub.offer_newer(&[]);
    let held = hub.fake.hold("codex", "install_copy");
    let id = started(&post(&hub.c, &hub.cookie, "jira/update"));
    wait_until("codex to be asked", || {
        hub.fake.calls().contains(&"codex install_copy jira".into())
    });
    assert_eq!(
        jobs(&hub.c, &hub.cookie),
        [json!({
            "id": id, "kind": "update", "plugin": "jira", "marketplace": hub.market,
            "agent": null, "url": null, "state": "running", "step": "updating",
            "error": null, "failures": [],
        })]
    );
    // The store has the new one by now.
    assert_eq!(started(&post(&hub.c, &hub.cookie, "jira/update")), id);
    held.add_permits(9);
    assert_eq!(ended(&hub.c, &hub.cookie, &id), None);
    let r = post(&hub.c, &hub.cookie, "jira/update");
    assert_error(&r, 409, "NO_UPDATE");

    let mut git = None;
    let (c, cookie, fake, _far) = far_and_newer(|c| {
        let noted = NotedGit::new(c);
        c.git = Some(noted.path.clone());
        git = Some(noted);
    });
    let git = git.unwrap();
    git.hold();
    let held = fake.hold("codex", "install_copy");
    let id = started(&post(&c, &cookie, "jira/update"));
    let step = || job(&c, &cookie, &id).unwrap()["step"].clone();
    assert_eq!(step(), "downloading");
    git.go();
    wait_until("codex to be asked", || {
        fake.calls().contains(&"codex install_copy jira".into())
    });
    assert_eq!(step(), "updating");
    held.add_permits(9);
    assert_eq!(ended(&c, &cookie, &id), None);
    assert_eq!(far_skill(&c), "2");
    assert_eq!(row(&list(&c, &cookie), "jira")["update"], Value::Null);
}

#[test]
fn an_update_that_ends_early() {
    let (mut c, cookie, fake, far) = far_and_newer(|_| {});
    let before = fake.plugins("codex");
    let is_as_before = |c: &TestCore, cookie: &str| {
        assert_eq!(far_skill(c), SKILL);
        assert_eq!(fake.plugins("codex"), before);
        assert!(pending(c).is_empty());
        assert_eq!(states(&list(c, cookie), "jira"), ["on"]);
        assert!(names_in(&plugins_dir(c, "work")).is_empty());
    };
    let code = |failed: Option<Value>| failed.unwrap()["error"]["code"].clone();

    let away = c.dir.path().join("away");
    fs::rename(&far.dir, &away).unwrap();
    assert_eq!(code(update(&c, &cookie, "jira")), "DOWNLOAD_FAILED");
    is_as_before(&c, &cookie);
    fs::rename(&away, &far.dir).unwrap();

    c.git = Some(waiting_git(&c, &gate(&c)));
    c.plugin_job_limit = Some(Duration::from_secs(1));
    c.restart();
    let cookie = sign_in(&c);
    assert_eq!(code(update(&c, &cookie, "jira")), "TIMED_OUT");
    is_as_before(&c, &cookie);
    c.git = None;
    c.plugin_job_limit = None;
    c.restart();
    let cookie = sign_in(&c);

    far.commit(&[("agents/x.md", "x")]);
    assert_eq!(code(update(&c, &cookie, "jira")), "CANT_INSTALL");
    is_as_before(&c, &cookie);
    let update = row(&list(&c, &cookie), "jira")["update"].clone();
    assert_eq!(update["blocked"], "extras");
    assert_eq!(update["extras"], json!(["agents"]));
}

#[test]
fn an_update_clears_the_failed_check() {
    let (c, cookie, _, far) = far_and_newer(|_| {});
    let found = "SELECT result FROM plugin_checks";
    let found: String = c.db().query_row(found, [], |r| r.get(0)).unwrap();
    let away = c.dir.path().join("away");
    fs::rename(&far.dir, &away).unwrap();
    let market = marketplaces(&c)[0].clone();
    refresh_and_check(&c, &cookie, market["id"].as_str().unwrap());
    let error = || row(&list(&c, &cookie), "jira")["updateError"].clone();
    let why = error();
    assert!(why.is_string());
    // What an earlier check found, for there to be an update.
    c.db()
        .execute(
            "INSERT INTO plugin_checks (marketplace_id, plugin, commit_id, result)
             VALUES (?1, 'jira', ?2, ?3)",
            [
                market["id"].as_str().unwrap(),
                market["commit"].as_str().unwrap(),
                &found,
            ],
        )
        .unwrap();

    let failed = update(&c, &cookie, "jira").unwrap();
    assert_eq!(failed["error"]["code"], "DOWNLOAD_FAILED");
    assert_eq!(error(), why);
    fs::rename(&away, &far.dir).unwrap();
    assert_eq!(update(&c, &cookie, "jira"), None);
    assert_eq!(error(), Value::Null);
    assert_eq!(far_skill(&c), "2");
}

/// Only Windows keeps a folder with an open file in it from being moved.
#[cfg(windows)]
#[test]
fn a_plugin_in_use_is_left_alone() {
    let mut hub = Hub::new();
    hub.switch(1, false);
    // Left from an earlier time: it stays as it is, too.
    put_pending(&hub.c, &hub.ids[1], "jira", true);
    hub.offer_newer(&[("jira/.mcp.json", MCP)]);
    hub.fake.cannot_use("codex", "odd");
    let left = hub.pending();
    let before = KINDS.map(|kind| hub.fake.plugins(kind));
    let calls = hub.fake.calls().len();
    let open = fs::File::open(store(&hub.c).join("plugins/jira/skills/a/SKILL.md")).unwrap();
    let failed = hub.update().unwrap();
    assert_eq!(
        failed["error"],
        json!({
            "code": "IN_USE",
            "message": "Some of its files are in use. End the conversations that use it, \
                        then try again.",
        })
    );
    assert_eq!(hub.in_store(), "1");
    assert_eq!(names_in(&store(&hub.c)), [".claude-plugin", "plugins"]);
    assert_eq!(KINDS.map(|kind| hub.fake.plugins(kind)), before);
    assert_eq!(hub.changes(calls), [""; 0]);
    assert_eq!(hub.pending(), left);

    drop(open);
    assert_eq!(hub.update(), None);
    assert_eq!(hub.in_store(), "2");
    assert!(hub.pending().is_empty());
}

#[test]
fn an_agent_that_cannot_use_the_new_one() {
    let mut hub = Hub::new();
    hub.offer_newer(&[("jira/.mcp.json", MCP)]);
    hub.fake.cannot_use("claude", "odd");
    hub.fake.cannot_use("codex", "odd");
    assert_eq!(hub.update(), None);
    assert_eq!(hub.in_store(), "2");
    assert_eq!(hub.states(), ["cant_use", "cant_use", "on"]);
    assert_eq!(hub.copy("codex"), Some((true, false)));
    assert_eq!(hub.copy("agy"), Some((true, true)));
    assert!(hub.pending().is_empty());

    fs::remove_file(hub.repo.dir.join("jira/.mcp.json")).unwrap();
    hub.offer_newer(&[]);
    assert_eq!(hub.update(), None);
    assert_eq!(hub.states(), ["off", "off", "on"]);
}

#[test]
fn one_an_agent_cannot_use_can_only_be_turned_off() {
    let hub = Hub::new();
    let files = [("skills/a/SKILL.md", SKILL), (".mcp.json", MCP)];
    put_in_store(&hub.c, "01GONE", "odd", &files);
    hub.fake.put("claude", found("odd", true, true));
    hub.fake.cannot_use("claude", "odd");
    let path = format!("{INSTALLED}/odd/agents/{}", hub.ids[0]);
    let r = browser(&hub.c, &hub.cookie, "PUT", &path, Some(r#"{"on":true}"#));
    let why = "This agent can't use this plugin's MCP server.";
    assert_eq!(
        failures(&ended(&hub.c, &hub.cookie, &started(&r))),
        &json!([{ "agent": hub.ids[0], "message": why }])
    );
    switch(&hub.c, &hub.cookie, "odd", &hub.ids[0], false);
    assert!(!hub.fake.plugins("claude").last().unwrap().enabled);
}

#[test]
fn one_agent_does_not_stop_the_rest() {
    let mut hub = Hub::new();
    hub.offer_newer(&[]);
    hub.fake.fail_times(
        "codex",
        "install_copy",
        "codex said no to me@example.com",
        2,
    );
    let failed = hub.update();
    let why = "codex said no to [email]";
    let expected = json!([{ "agent": hub.ids[1], "message": why }]);
    assert_eq!(failures(&failed), &expected);
    let message = &failed.as_ref().unwrap()["error"]["message"];
    assert_eq!(message, "Couldn't change B");
    assert_eq!(hub.in_store(), "2");
    assert_eq!(hub.copy("codex"), Some((false, true)));
    assert_eq!(hub.copy("agy"), Some((true, true)));
    assert_eq!(hub.pending(), [format!("{} jira 1", hub.ids[1])]);
    assert_eq!(hub.why(1).as_deref(), Some(why));

    hub.offer_newer(&[]);
    hub.fake.fail_times("codex", "install_copy", "no", 1);
    assert_eq!(hub.update(), None);
    assert_eq!(hub.copy("codex"), Some((true, true)));
    assert!(hub.pending().is_empty());

    // Nobody knows whether it is on there: nothing is written down. One that keeps no copy has
    // the new one all the same.
    hub.offer_newer(&[]);
    hub.fake.fail("claude", "list", "claude cannot be read");
    hub.fake.fail("codex", "list", "codex cannot be read");
    let failed = hub.update();
    let expected = json!([{ "agent": hub.ids[1], "message": "codex cannot be read" }]);
    assert_eq!(failures(&failed), &expected);
    assert_eq!(hub.in_store(), "4");
    assert_eq!(hub.copy("agy"), Some((true, true)));
    assert!(hub.pending().is_empty());
    assert_eq!(hub.shown("old"), [Value::Null, Value::Null, Value::Null]);
    hub.fake.mend("claude", "list");
    hub.fake.mend("codex", "list");
    let old = json!({ "version": "3.0.0" });
    assert_eq!(hub.shown("old"), [Value::Null, old, Value::Null]);
}

/// Where an update of an agent can be cut off: before and after its copy is installed, and once
/// it is off again.
const CUTS: [&str; 3] = ["install_copy", "install_copy done", "set_on done"];

#[test]
fn an_update_goes_on_after_a_failure() {
    for cut in CUTS {
        let mut hub = Hub::new();
        hub.switch(1, false);
        hub.offer_newer(&[]);
        hub.fake.fail_times("codex", cut, "no", 1);
        assert_eq!(hub.update(), None, "{cut}");
        assert_eq!(hub.copy("codex"), Some((true, false)), "{cut}");
        assert!(hub.pending().is_empty(), "{cut}");

        hub.offer_newer(&[]);
        hub.fake.fail_times("codex", cut, "no", 2);
        let failed = hub.update();
        // The copy is there the second time: it is not installed again.
        let is_done_the_second_time = cut == "install_copy done";
        if is_done_the_second_time {
            assert_eq!(failed, None);
        } else {
            failures(&failed);
            assert_eq!(hub.pending(), [format!("{} jira 0", hub.ids[1])], "{cut}");
            assert_eq!(hub.settle(1), None, "{cut}");
        }
        hub.fake.mend("codex", cut);
        assert_eq!(hub.copy("codex"), Some((true, false)), "{cut}");
        assert!(hub.pending().is_empty(), "{cut}");

        // It hangs, and is ended.
        hub.offer_newer(&[]);
        hub.c.plugin_settle_limit = Some(Duration::from_secs(2));
        hub.restart();
        let held = hub.fake.hold("codex", cut);
        let failed = hub.update();
        held.add_permits(9);
        if is_done_the_second_time {
            assert_eq!(failed, None);
        } else {
            assert_eq!(failures(&failed)[0]["message"], "This took too long.");
            assert_eq!(hub.settle(1), None, "{cut}");
        }
        assert_eq!(hub.copy("codex"), Some((true, false)), "{cut}");
        assert!(hub.pending().is_empty(), "{cut}");
    }
}

#[test]
fn an_update_goes_on_after_a_stop() {
    for cut in CUTS {
        let mut hub = Hub::new();
        hub.switch(1, false);
        hub.offer_newer(&[]);
        let held = hub.fake.hold("codex", cut);
        started(&post(&hub.c, &hub.cookie, "jira/update"));
        let method = cut.trim_end_matches(" done");
        wait_until("codex to be asked", || {
            let calls = hub.fake.calls();
            calls
                .iter()
                .any(|call| call.starts_with(&format!("codex {method}")))
        });
        let is_there = || match cut {
            "install_copy" => hub.copy("codex") == Some((false, false)),
            "install_copy done" => hub.copy("codex") == Some((true, true)),
            _ => hub.copy("codex") == Some((true, false)),
        };
        wait_until("it to be there", is_there);
        assert_eq!(hub.pending().len(), 2, "{cut}");
        // For what the start does again; stopping has ended the job by then.
        hub.c.stop();
        held.add_permits(9);
        hub.restart();
        wait_until("the start to go on", || {
            jobs(&hub.c, &hub.cookie).is_empty()
        });
        assert_eq!(hub.in_store(), "2", "{cut}");
        assert_eq!(hub.copy("codex"), Some((true, false)), "{cut}");
        assert_eq!(hub.copy("agy"), Some((true, true)), "{cut}");
        assert_eq!(hub.states(), ["on", "off", "on"], "{cut}");
        assert!(hub.pending().is_empty(), "{cut}");
    }
}

#[test]
fn tries_one_agent_again() {
    let mut hub = Hub::new();
    hub.switch(1, false);
    hub.offer_newer(&[]);
    hub.fake.fail_times("codex", "set_on", "no", 2);
    failures(&hub.update());
    assert_eq!(hub.copy("codex"), Some((true, true)));

    let held = hub.fake.hold("codex", "set_on");
    let path = format!("JIRA/agents/{}/settle", hub.ids[1]);
    let calls = hub.fake.calls().len();
    let id = started(&post(&hub.c, &hub.cookie, &path));
    wait_until("codex to be asked", || !hub.changes(calls).is_empty());
    assert_eq!(
        jobs(&hub.c, &hub.cookie),
        [json!({
            "id": id, "kind": "settle", "plugin": "jira", "marketplace": hub.market,
            "agent": hub.ids[1], "url": null, "state": "running", "step": "updating",
            "error": null, "failures": [],
        })]
    );
    assert_eq!(started(&post(&hub.c, &hub.cookie, &path)), id);
    held.add_permits(9);
    assert_eq!(ended(&hub.c, &hub.cookie, &id), None);
    assert_eq!(hub.copy("codex"), Some((true, false)));
    assert_eq!(hub.changes(calls), ["codex set_on jira false"]);
    assert!(hub.pending().is_empty());

    // Two that could not be read at the time, and so were not written down.
    for (on, copy) in [(false, (true, false)), (true, (true, true))] {
        hub.switch(1, on);
        hub.offer_newer(&[]);
        hub.fake.fail("codex", "list", "cannot read it");
        failures(&hub.update());
        hub.fake.mend("codex", "list");
        assert_eq!(hub.copy("codex"), Some((false, on)));
        assert!(hub.pending().is_empty());
        assert_eq!(hub.settle(1), None);
        assert_eq!(hub.copy("codex"), Some(copy));
        assert!(hub.pending().is_empty());
    }
    // The agent with folders, where it is off: only the folder.
    hub.switch(2, false);
    hub.offer_newer(&[]);
    hub.fake.fail("agy", "list", "cannot read it");
    failures(&hub.update());
    hub.fake.mend("agy", "list");
    assert!(!hub.has_new_folder());
    assert_eq!(hub.settle(2), None);
    assert!(hub.has_new_folder());
    assert_eq!(hub.copy("agy"), None);
}

#[test]
fn retries_that_are_refused() {
    let hub = Hub::new();
    let (c, cookie) = (&hub.c, &hub.cookie);
    let away = c.home().join(".claude-away");
    fs::create_dir(&away).unwrap();
    let away_id = agent(c, "claude", "D", Some(&away));
    fs::remove_dir(&away).unwrap();
    hub.fake.fail("codex", "list", "codex cannot be read");
    let hint = list(c, cookie)["agents"][3]["reason"].clone();
    let not_found = json!("Not found.");
    for (plugin, agent, status, code, message) in [
        ("none", hub.ids[0].as_str(), 404, "NOT_FOUND", &not_found),
        ("jira", "01NOSUCH", 404, "NOT_FOUND", &not_found),
        ("jira", &away_id, 409, "UNAVAILABLE", &hint),
        (
            "jira",
            &hub.ids[1],
            409,
            "UNAVAILABLE",
            &json!("codex cannot be read"),
        ),
    ] {
        let r = post(c, cookie, &format!("{plugin}/agents/{agent}/settle"));
        assert_error(&r, status, code);
        assert_eq!(r.json()["error"]["message"], *message);
    }
    let path = format!("{INSTALLED}/jira/agents/{}/settle", hub.ids[0]);
    let r = browser(c, cookie, "POST", &path, Some("[]"));
    assert_error(&r, 400, "BAD_REQUEST");
    assert!(jobs(c, cookie).is_empty());
    assert!(hub.pending().is_empty());

    // What is written down can be tried, and says why it fails.
    put_pending(c, &hub.ids[1], "jira", false);
    let failed = hub.settle(1);
    let why = "codex cannot be read";
    let expected = json!([{ "agent": hub.ids[1], "message": why }]);
    assert_eq!(failures(&failed), &expected);
    assert_eq!(hub.why(1).as_deref(), Some(why));
}

#[test]
fn the_start_goes_on_with_what_was_left() {
    let mut hub = Hub::new();
    let calls = hub.fake.calls().len();
    hub.restart();
    // Each agent is asked once, whether it lacks a plugin.
    wait_until("the look", || hub.fake.calls().len() >= calls + 3);
    assert!(jobs(&hub.c, &hub.cookie).is_empty());
    assert_eq!(hub.fake.calls().len(), calls + 3);
    assert!(hub.changes(calls).is_empty());

    put_pending(&hub.c, &hub.ids[1], "jira", false);
    put_pending(&hub.c, &hub.ids[2], "jira", true);
    let held = hub.fake.hold("codex", "list");
    hub.fake.fail("agy", "set_on", "agy said no");
    // It serves before that job is done.
    hub.restart();
    let refreshing = started(&refresh(&hub.c, &hub.cookie, &hub.market));
    let shown = jobs(&hub.c, &hub.cookie);
    let first = shown[0]["id"].as_str().unwrap().to_string();
    assert_eq!(
        shown[0],
        json!({
            "id": first, "kind": "settle", "plugin": null, "marketplace": null,
            "agent": null, "url": null, "state": "running", "step": "updating",
            "error": null, "failures": [],
        })
    );
    assert_eq!(shown[1]["id"], refreshing.as_str());
    assert_eq!(shown[1]["state"], "waiting");
    held.add_permits(9);
    let failed = ended(&hub.c, &hub.cookie, &first);
    let expected = json!([{ "agent": hub.ids[2], "message": "agy said no" }]);
    assert_eq!(failures(&failed), &expected);
    assert_eq!(
        hub.changes(calls),
        ["codex set_on jira false", "agy set_on jira true"]
    );
    assert_eq!(hub.copy("codex"), Some((true, false)));
    assert_eq!(hub.pending(), [format!("{} jira 1", hub.ids[2])]);
}

#[test]
fn a_switch_goes_before_what_was_left() {
    let mut hub = Hub::new();
    hub.switch(1, false);
    hub.switch(2, false);
    hub.offer_newer(&[]);
    hub.fake.fail_times("codex", "install_copy", "no", 2);
    hub.fake.fail_times("agy", "convert", "no", 2);
    failures(&hub.update());
    assert_eq!(hub.pending().len(), 2);
    for (agent, kind) in [(1, "codex"), (2, "agy")] {
        hub.switch(agent, true);
        assert_eq!(hub.copy(kind), Some((true, true)), "{kind}");
    }
    assert!(hub.has_new_folder());
    assert!(hub.pending().is_empty());

    // Off again, and it fails: what its user wants is kept.
    hub.offer_newer(&[]);
    hub.fake.fail_times("codex", "install_copy", "no", 4);
    failures(&hub.update());
    let path = format!("{INSTALLED}/jira/agents/{}", hub.ids[1]);
    let r = browser(&hub.c, &hub.cookie, "PUT", &path, Some(r#"{"on":false}"#));
    failures(&ended(&hub.c, &hub.cookie, &started(&r)));
    assert_eq!(hub.pending(), [format!("{} jira 0", hub.ids[1])]);
    assert_eq!(hub.settle(1), None);
    assert_eq!(hub.copy("codex"), Some((true, false)));
}

#[test]
fn on_another_machine() {
    let mut there = Hub::new();
    there.offer_newer(&[]);
    let mut here = Hub::new();
    here.offer_newer(&[]);
    connect_to(&here.c, "m1", &there.c);
    let calls = here.fake.calls();
    let settle = format!("agents/{}/settle", there.ids[1]);
    let path = |rest: &str| format!("/api/machines/m1/api/plugins/installed/jira/{rest}");
    for rest in ["update", settle.as_str()] {
        let r = with_token(&here.c, "POST", &path(rest), Some("{}"));
        assert_error(&r, 403, "BROWSER_ONLY");
    }
    assert!(jobs(&there.c, &there.cookie).is_empty());
    there.fake.fail_times("codex", "install_copy", "no", 2);
    let r = browser(&here.c, &here.cookie, "POST", &path("update"), Some("{}"));
    failures(&ended(&there.c, &there.cookie, &started(&r)));
    assert_eq!(there.in_store(), "2");
    let r = browser(&here.c, &here.cookie, "POST", &path(&settle), Some("{}"));
    assert_eq!(ended(&there.c, &there.cookie, &started(&r)), None);
    assert_eq!(there.copy("codex"), Some((true, true)));
    assert_eq!(here.in_store(), "1");
    assert_eq!(here.fake.calls(), calls);
}

#[test]
fn each_agent_has_its_own_time() {
    let mut hub = Hub::new();
    hub.switch(1, false);
    hub.offer_newer(&[]);
    hub.c.plugin_job_limit = Some(Duration::from_secs(5));
    hub.c.plugin_settle_limit = Some(Duration::from_secs(3));
    hub.restart();
    // Twice three seconds: longer than a job may take.
    hub.fake.hold("codex", "install_copy");
    let failed = hub.update();
    let why = "This took too long.";
    let expected = json!([{ "agent": hub.ids[1], "message": why }]);
    assert_eq!(failures(&failed), &expected);
    assert_eq!(hub.copy("agy"), Some((true, true)));
    assert_eq!(hub.pending(), [format!("{} jira 0", hub.ids[1])]);
    assert_eq!(hub.why(1).as_deref(), Some(why));
}

#[test]
fn a_removed_plugin_does_not_come_back() {
    let mut hub = Hub::new();
    hub.offer_newer(&[]);
    let folder = store(&hub.c);
    let marker = fs::read_to_string(folder.join("plugins/jira/.alweice-hub.json")).unwrap();
    assert_eq!(hub.update(), None);
    // It could not be deleted.
    write(&folder, ".old-jira/.alweice-hub.json", &marker);
    write(&folder, ".old-jira/skills/a/SKILL.md", SKILL);
    assert_eq!(uninstall(&hub.c, &hub.cookie, "jira"), None);
    hub.restart();
    assert_eq!(row(&list(&hub.c, &hub.cookie), "jira")["installed"], false);
    assert_eq!(names_in(&folder), [".claude-plugin", "plugins"]);
    assert!(names_in(&folder.join("plugins")).is_empty());
}

#[test]
fn says_which_agents_are_old() {
    let (c, cookie, fake, _) = core_with_agents(&["claude", "codex", "agy"]);
    fake.turn_on_copies("codex");
    fake.have_no_off("agy");
    let versioned = r#"{"version":"1.13.0"}"#;
    let names = [
        "same", "raised", "bare", "equal", "unknown", "made-up", "none", "outside",
    ];
    for name in names {
        let files = [
            ("skills/a/SKILL.md", SKILL),
            (".claude-plugin/plugin.json", versioned),
        ];
        put_in_store(&c, "01GONE", name, &files);
    }
    let packed = |name: &str| Marker::read(&store(&c).join("plugins").join(name)).unwrap();
    let earlier = |name: &str| Marker {
        packed_at: "2026-01-01T00:00:00Z".into(),
        ..packed(name)
    };
    let put = |kind: &str, name: &str, packed: Option<Marker>, version: Option<&str>| {
        let version = version.map(str::to_string);
        let plugin = found(name, true, true);
        fake.put(
            kind,
            Found {
                packed,
                version,
                ..plugin
            },
        );
    };
    put("codex", "same", Some(packed("same")), Some("1.12.1"));
    put("codex", "raised", Some(earlier("raised")), Some("1.12.1"));
    put("codex", "bare", None, Some("1.12.1"));
    put("codex", "equal", Some(earlier("equal")), Some("1.13.0"));
    put("codex", "unknown", None, None);
    put("codex", "made-up", None, Some("0.0.0-g2de0088"));
    fake.put("codex", found("outside", false, true));
    // It keeps no copy.
    put("claude", "raised", None, Some("1.12.1"));

    let old_in = |agent: usize, name: &str| {
        let row = row(&list(&c, &cookie), name);
        assert_eq!(row["agents"][agent]["pending"], Value::Null);
        row["agents"][agent]["old"].clone()
    };
    let unknown = json!({ "version": null });
    for (name, old) in [
        ("same", Value::Null),
        ("raised", json!({ "version": "1.12.1" })),
        ("bare", json!({ "version": "1.12.1" })),
        ("equal", unknown.clone()),
        ("unknown", unknown.clone()),
        ("made-up", unknown.clone()),
        ("none", Value::Null),
        ("outside", Value::Null),
    ] {
        assert_eq!(old_in(1, name), old, "{name}");
        assert_eq!(old_in(0, name), Value::Null, "{name}");
    }

    // The folder of the projects: missing, and from an earlier packing.
    assert_eq!(old_in(2, "raised"), Value::Null);
    let folder = |name: &str| {
        let folder = format!("projects/on/{name}/.agents/plugins/{name}");
        let folder = plugins_dir(&c, &folder);
        write(&folder, "plugin.json", "{}");
        let marker = json!(earlier(name)).to_string();
        write(&folder, ".alweice-hub.json", &marker);
    };
    folder("raised");
    folder("outside");
    fake.put("agy", found("outside", false, true));
    assert_eq!(old_in(2, "raised"), unknown);
    assert_eq!(old_in(2, "outside"), Value::Null);
    assert_eq!(old_in(1, "same"), Value::Null);

    fake.fail("codex", "list", "cannot read it");
    assert_eq!(old_in(1, "raised"), Value::Null);
    fs::remove_dir_all(c.bin()).unwrap();
    assert_eq!(old_in(2, "raised"), Value::Null);
}

#[test]
fn says_what_is_left() {
    let mut hub = Hub::new();
    let none = [Value::Null, Value::Null, Value::Null];
    assert_eq!(hub.shown("pending"), none);
    hub.offer_newer(&[]);
    hub.fake
        .fail_times("codex", "install_copy", "codex said no", 2);
    failures(&hub.update());
    let left = json!({ "ownLeft": false, "error": "codex said no" });
    let left = [Value::Null, left, Value::Null];
    assert_eq!(hub.shown("pending"), left);
    assert_eq!(hub.shown("old")[1], json!({ "version": "1.0.0" }));

    let held = hub.fake.hold("codex", "install_copy");
    let path = format!("jira/agents/{}/settle", hub.ids[1]);
    let id = started(&post(&hub.c, &hub.cookie, &path));
    assert_eq!(hub.shown("pending"), none);
    held.add_permits(9);
    assert_eq!(ended(&hub.c, &hub.cookie, &id), None);
    assert_eq!(hub.shown("pending"), none);
    assert_eq!(hub.shown("old"), none);

    // Not tried yet; and the job of a start is about all of them.
    put_pending(&hub.c, &hub.ids[2], "JIRA", true);
    let untried = json!({ "ownLeft": false, "error": null });
    assert_eq!(hub.shown("pending")[2], untried);
    let held = hub.fake.hold("agy", "set_on");
    hub.restart();
    assert_eq!(hub.shown("pending"), none);
    held.add_permits(9);
    wait_until("the start to go on", || {
        jobs(&hub.c, &hub.cookie).is_empty()
    });
    assert_eq!(hub.shown("pending"), none);
}
