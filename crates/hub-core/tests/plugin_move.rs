//! Moving plugins users installed in their agents themselves to the Hub (PRD-55). Marketplaces
//! are Git repositories on this machine and the agents' plugins are in memory
//! (`common::plugins`); no real CLI and no real account is ever touched.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::PathBuf;

use common::live::wait_until;
use common::machines::{browser, connect_to, with_token};
use common::plugins::{
    FakePlugins, Files, INSTALLED, NotedGit, Repo, SKILL, add, assert_error, core_with_agents,
    core_with_agents_and, default_dir, ended, found, install as put_in_store, job, jobs, list,
    marketplaces, names_in, outside, own, plugins_dir, read_files, refresh, row, some_files,
    started, store, write,
};
use common::{Resp, TestCore, sign_in};
use hub_agent::plugins::{Found, Marker};
use serde_json::{Value, json};

const MCP: &str = r#"{"mcpServers":{"odd":{"command":"x"}}}"#;

/// A marketplace called `name` offering each of `plugins` from the folder of its name.
fn offering(name: &str, plugins: &[&str]) -> Value {
    let plugin = |name: &&str| json!({ "name": name, "source": format!("./{name}") });
    let plugins: Vec<Value> = plugins.iter().map(plugin).collect();
    json!({ "name": name, "plugins": plugins })
}

/// The plugins the agent has that are not the Hub's.
fn theirs(c: &TestCore, cookie: &str, agent: &str) -> Vec<Value> {
    let answer = outside(c, cookie, agent);
    assert_eq!(answer["error"], Value::Null);
    answer["plugins"].as_array().unwrap().clone()
}

/// `move` of each of [`theirs`], or why it cannot be moved.
fn moves(c: &TestCore, cookie: &str, agent: &str) -> Vec<Value> {
    let rows = theirs(c, cookie, agent).into_iter();
    let what = |row: Value| match &row["move"] {
        Value::Null => row["blocked"].clone(),
        to_move => to_move.clone(),
    };
    rows.map(what).collect()
}

/// A `move` of which there is nothing more to say.
fn movable(market: &str, plugin: &str, version: Value, others: &[&String]) -> Value {
    json!({ "marketplace": market, "plugin": plugin, "version": version, "unchecked": false,
            "savedData": false, "unknownSource": false, "alsoHub": false, "stays": null,
            "others": others })
}

/// `row` with other values in `fields`.
fn with(mut row: Value, fields: Value) -> Value {
    for (key, value) in fields.as_object().unwrap() {
        assert!(row.get(key).is_some(), "{key}");
        row[key] = value.clone();
    }
    row
}

fn versioned(version: &str) -> String {
    json!({ "version": version }).to_string()
}

#[test]
fn says_what_can_be_moved() {
    let (c, cookie, fake, ids) = core_with_agents(&["claude", "codex", "agy"]);
    let mut offered = offering("qa", &["jira", "far"]);
    offered["plugins"][1]["source"] = json!({ "source": "github", "repo": "owner/far" });
    let files = [
        ("jira/skills/a/SKILL.md", SKILL),
        ("jira/.claude-plugin/plugin.json", &*versioned("1.13.0")),
    ];
    let repo = Repo::market(&c, "qa", &offered, &files);
    let id = add(&c, &cookie, &repo.url());
    fake.put("claude", own("jira", Some("qa"), "1.12.1", true));
    fake.put("codex", own("jira", Some("team-tools"), "1.9.0", false));
    let jira = theirs(&c, &cookie, &ids[0])[0].clone();
    assert_eq!(jira["version"], "1.12.1");
    let can_be = movable(&id, "jira", json!("1.13.0"), &[&ids[1], &ids[2]]);
    assert_eq!(jira["move"], can_be);
    let jira = theirs(&c, &cookie, &ids[1])[0].clone();
    assert_eq!(jira["version"], "1.9.0");
    assert_eq!(jira["marketplace"], "team-tools");
    assert_eq!(jira["blocked"], "no_marketplace");

    fake.put("agy", own("far", Some("qa"), "3.0.0", true));
    let far = movable(&id, "far", Value::Null, &[&ids[0], &ids[1]]);
    let far = with(far, json!({ "unchecked": true }));
    assert_eq!(moves(&c, &cookie, &ids[2]), [far]);

    // Installed: what the store has counts, not what the marketplace has now.
    let files = [
        ("skills/a/SKILL.md", SKILL),
        (".claude-plugin/plugin.json", &*versioned("1.13.0")),
    ];
    put_in_store(&c, &id, "jira", &files);
    repo.commit(&[("jira/.claude-plugin/plugin.json", &versioned("1.14.0"))]);
    let job = started(&refresh(&c, &cookie, &id));
    assert_eq!(ended(&c, &cookie, &job), None);
    let listed = list(&c, &cookie);
    assert_eq!(row(&listed, "jira")["update"]["version"], "1.14.0");
    let there = movable(&id, "jira", json!("1.13.0"), &[]);
    assert_eq!(moves(&c, &cookie, &ids[0]), [there]);
}

#[test]
fn says_why_nothing_can_be_moved() {
    let (c, cookie, fake, ids) = core_with_agents(&["claude", "agy"]);
    fake.have_one_per_name("agy");
    let names = ["extra", "taken", "nobody", "left"];
    let mut files = names
        .map(|name| (format!("{name}/skills/a/SKILL.md"), SKILL))
        .to_vec();
    files.push(("extra/agents/x.md".into(), "x"));
    let files: Vec<(&str, &str)> = files.iter().map(|(path, text)| (&**path, *text)).collect();
    add(
        &c,
        &cookie,
        &Repo::market(&c, "qa", &offering("qa", &names), &files).url(),
    );
    // Its marketplace is not there any more, either.
    put_in_store(&c, "01ANOTHER", "taken", &[("skills/a/SKILL.md", SKILL)]);
    for name in ["extra", "taken"] {
        fake.put("claude", own(name, Some("qa"), "1.0.0", true));
        fake.put("agy", own(name, None, "1.0.0", true));
    }
    fake.put("claude", found("left", true, true));
    assert_eq!(
        moves(&c, &cookie, &ids[0]),
        ["extras", "leftover", "same_name"]
    );
    assert_eq!(moves(&c, &cookie, &ids[1]), ["extras", "same_name"]);
}

#[test]
fn an_agent_that_does_not_say_where_it_came_from() {
    let (c, cookie, fake, ids) = core_with_agents(&["agy"]);
    fake.have_one_per_name("agy");
    let markets = ["one", "two"].map(|name| {
        let files = [("jira/skills/a/SKILL.md", SKILL)];
        let repo = Repo::market(&c, name, &offering(name, &["jira"]), &files);
        add(&c, &cookie, &repo.url())
    });
    fake.put("agy", own("jira", None, "1.0.0", true));
    let version = row_of(&list(&c, &cookie), &markets[0])["version"].clone();
    let there = movable(&markets[0], "jira", version, &[]);
    let there = with(there, json!({ "unknownSource": true }));
    assert_eq!(moves(&c, &cookie, &ids[0]), [there]);

    // Another name to the store, and the same one to some file systems.
    fake.take("agy", "jira");
    fake.put("agy", own("Jira", None, "1.0.0", true));
    assert_eq!(moves(&c, &cookie, &ids[0]), ["unknown_source"]);
}

/// The only row of the marketplace with the id `market`.
fn row_of(list: &Value, market: &str) -> Value {
    let rows = list["plugins"].as_array().unwrap().iter();
    let rows: Vec<&Value> = rows.filter(|row| row["marketplace"] == market).collect();
    assert_eq!(rows.len(), 1, "{list}");
    rows[0].clone()
}

/// A core with one agent, whose marketplace `qa` offers `jira` with an MCP server.
fn one_agent() -> (TestCore, String, FakePlugins, String) {
    let (c, cookie, fake, ids) = core_with_agents(&["claude"]);
    let files = [("jira/skills/a/SKILL.md", SKILL), ("jira/.mcp.json", MCP)];
    let repo = Repo::market(&c, "qa", &offering("qa", &["jira"]), &files);
    add(&c, &cookie, &repo.url());
    (c, cookie, fake, ids[0].clone())
}

#[test]
fn why_an_agent_is_not_moved() {
    let (c, cookie, fake, id) = one_agent();
    let other_hub = Found {
        from_other_hub: true,
        ..own("jira", Some("alweice-hub-zq81"), "1.0.0", true)
    };
    fake.put("claude", other_hub.clone());
    assert_eq!(moves(&c, &cookie, &id), ["other_hub"]);
    fake.cannot_use("claude", "odd");
    assert_eq!(moves(&c, &cookie, &id), ["other_hub"]);
    fake.take("claude", "jira");
    fake.put("claude", own("jira", Some("qa"), "1.0.0", true));
    assert_eq!(moves(&c, &cookie, &id), ["cant_use"]);
    fake.put("claude", other_hub);
    assert_eq!(moves(&c, &cookie, &id), ["other_hub", "cant_use"]);
}

#[test]
fn several_copies_in_one_agent() {
    let (c, cookie, fake, id) = one_agent();
    let market = marketplaces(&c)[0]["id"].as_str().unwrap().to_string();
    fake.save_data("claude", "jira", "elsewhere");
    fake.put("claude", own("jira", Some("elsewhere"), "0.9.0", true));
    fake.put("claude", own("jira", Some("another"), "0.8.0", true));
    let blocked = [json!("no_marketplace"), json!("no_marketplace")];
    assert_eq!(moves(&c, &cookie, &id), blocked);

    fake.put("claude", own("jira", Some("qa"), "1.0.0", false));
    let shown = moves(&c, &cookie, &id);
    assert_eq!(shown[..2], blocked);
    let version = shown[2]["version"].clone();
    let there = with(
        movable(&market, "jira", version, &[]),
        json!({ "stays": "another" }),
    );
    assert_eq!(shown[2], there);

    fake.save_data("claude", "jira", "qa");
    put_in_store(&c, &market, "jira", &[("skills/a/SKILL.md", SKILL)]);
    fake.put("claude", found("jira", true, true));
    let there = with(there, json!({ "savedData": true, "alsoHub": true }));
    let shown = moves(&c, &cookie, &id);
    let there = with(there, json!({ "version": shown[2]["version"] }));
    assert_eq!(shown[2], there);
}

/// Goes on `BESIDE` the user's own.
const BESIDE: &str = "codex";
/// Goes by name alone.
const ONLY: &str = "agy";

/// One agent of a kind, with `jira` 1 of the user's own, which the store has as version 2.
struct Hub {
    c: TestCore,
    cookie: String,
    fake: FakePlugins,
    id: String,
    kind: &'static str,
}

impl Hub {
    fn new(kind: &'static str, on: bool) -> Hub {
        let (c, cookie, fake, ids) = core_with_agents(&[kind]);
        let from = match kind {
            ONLY => {
                fake.have_one_per_name(kind);
                None
            }
            _ => {
                fake.turn_on_copies(kind);
                Some("qa")
            }
        };
        let files = [
            ("jira/skills/a/SKILL.md", "newer"),
            ("jira/.claude-plugin/plugin.json", &*versioned("3.0.0")),
        ];
        let repo = Repo::market(&c, "qa", &offering("qa", &["jira"]), &files);
        let market = add(&c, &cookie, &repo.url());
        let files = [
            ("skills/a/SKILL.md", SKILL),
            (".claude-plugin/plugin.json", &*versioned("2.0.0")),
        ];
        put_in_store(&c, &market, "jira", &files);
        fake.put(kind, own("jira", from, "1.0.0", on));
        Hub {
            c,
            cookie,
            fake,
            id: ids[0].clone(),
            kind,
        }
    }

    /// Writes down that the user's own is to be moved.
    fn put_row(&self, on: bool, had_ours: bool) {
        let from = if self.kind == ONLY { "" } else { "qa" };
        let sql = "INSERT INTO plugin_pending (agent_id, plugin, is_on, own, had_ours, error)
                   VALUES (?1, 'jira', ?2, ?3, ?4, NULL)";
        let db = self.c.db();
        db.execute(sql, (&self.id, on, from, had_ours)).unwrap();
    }

    /// `is_on own had_ours` of what is left to do.
    fn row(&self) -> Option<String> {
        let sql = "SELECT group_concat(is_on || ' ' || own || ' ' || had_ours) FROM plugin_pending";
        self.c.db().query_row(sql, [], |r| r.get(0)).unwrap()
    }

    fn restart(&mut self) {
        self.c.restart();
        self.cookie = sign_in(&self.c);
    }

    /// Starts the core again and waits for what it goes on with, which it tries once.
    fn go_on(&mut self) {
        self.restart();
        wait_until("the start to go on", || {
            let jobs = jobs(&self.c, &self.cookie);
            jobs.iter().all(|job| job["state"] == "failed")
        });
    }

    /// Asks for another try; the job.
    fn try_again(&self) -> String {
        let path = format!("{INSTALLED}/jira/agents/{}/settle", self.id);
        let r = browser(&self.c, &self.cookie, "POST", &path, Some("{}"));
        started(&r)
    }

    /// Tries again; why it failed.
    fn settle(&self) -> Option<String> {
        let failed = ended(&self.c, &self.cookie, &self.try_again())?;
        assert_eq!(failed["error"]["code"], "AGENTS_FAILED", "{failed}");
        let failures = failed["failures"].as_array().unwrap();
        assert_eq!(failures.len(), 1, "{failed}");
        assert_eq!(failures[0]["agent"], self.id.as_str());
        Some(failures[0]["message"].as_str().unwrap().to_string())
    }

    /// The versions in the agent, each with whether it is on, the user's own first.
    fn has(&self) -> Vec<(bool, String, bool)> {
        let mut plugins = self.fake.plugins(self.kind);
        plugins.retain(|p| p.name == "jira");
        plugins.sort_by_key(|p| p.ours);
        let packed = Marker::read(&store(&self.c).join("plugins/jira"));
        for plugin in plugins.iter().filter(|p| p.ours) {
            assert_eq!(plugin.packed, packed);
        }
        let told = plugins.into_iter();
        told.map(|p| (p.ours, p.version.unwrap(), p.enabled))
            .collect()
    }

    /// What was asked of the agent since the first `before` calls, but for listing.
    fn changes(&self, before: usize) -> Vec<String> {
        let calls = self.fake.calls().split_off(before);
        let calls = calls.iter().filter_map(|call| {
            let call = call.strip_prefix(self.kind).unwrap().trim_start();
            (call != "list" && call != "convert jira").then(|| call.to_string())
        });
        calls.collect()
    }

    fn backup(&self) -> PathBuf {
        plugins_dir(&self.c, "backup").join(&self.id).join("jira")
    }

    /// `backed_up` files are in the backup, and nothing unfinished is beside it.
    fn assert_backup(&self, backed_up: Option<&Files>) {
        let names = names_in(self.backup().parent().unwrap());
        match backed_up {
            Some(files) => {
                assert_eq!(names, ["jira"]);
                assert_eq!(&read_files(&self.backup()), files);
            }
            None => assert!(names.is_empty(), "{names:?}"),
        }
    }

    fn put_backup(&self, files: &Files) {
        for (rel, text) in files {
            write(&self.backup(), rel, text);
        }
    }

    fn pending(&self) -> Value {
        row(&list(&self.c, &self.cookie), "jira")["agents"][0]["pending"].clone()
    }
}

fn ours(on: bool) -> (bool, String, bool) {
    (true, "2.0.0".into(), on)
}

fn users(on: bool) -> (bool, String, bool) {
    (false, "1.0.0".into(), on)
}

#[test]
fn settles_a_move_side_by_side() {
    for on in [true, false] {
        let hub = Hub::new(BESIDE, on);
        hub.put_row(on, false);
        let before = hub.fake.calls().len();
        assert_eq!(hub.settle(), None);
        let set_on = format!("set_on jira {on}");
        assert_eq!(
            hub.changes(before),
            ["install_copy jira", &set_on, "remove_own jira qa"]
        );
        assert_eq!(hub.has(), [ours(on)]);
        assert_eq!(hub.row(), None);
    }
}

#[test]
fn a_move_that_fails_side_by_side() {
    // Taken back, whichever step fails.
    let mut hub = Hub::new(BESIDE, false);
    for step in ["install_copy", "install_copy done", "set_on"] {
        hub.put_row(false, false);
        hub.fake.fail(BESIDE, step, "codex said no");
        assert_eq!(hub.settle().as_deref(), Some("codex said no"), "{step}");
        assert_eq!(hub.has(), [users(false)], "{step}");
        assert_eq!(hub.row(), None, "{step}");
        hub.fake.mend(BESIDE, step);
    }

    // It cannot be.
    hub.put_row(false, false);
    hub.fake.fail(BESIDE, "set_on", "codex said no");
    hub.fake.fail(BESIDE, "remove", "nor this");
    assert_eq!(hub.settle().as_deref(), Some("codex said no"));
    assert_eq!(hub.has(), [users(false), ours(true)]);
    assert_eq!(hub.row().as_deref(), Some("0 qa 0"));
    let left = json!({ "error": "codex said no" });
    assert_eq!(hub.pending(), left);
    hub.fake.mend(BESIDE, "remove");
    hub.fake.mend(BESIDE, "set_on");
    assert_eq!(hub.settle(), None);
    assert_eq!(hub.has(), [ours(false)]);
    assert_eq!(hub.row(), None);

    // Nobody can tell whether it is gone.
    hub.fake
        .put(BESIDE, own("jira", Some("qa"), "1.0.0", false));
    hub.fake.with_only_own(BESIDE, "jira");
    hub.put_row(false, false);
    hub.fake.fail(BESIDE, "set_on", "codex said no");
    let held = hub.fake.hold(BESIDE, "remove");
    let job = hub.try_again();
    wait_until("the removal", || hub.fake.has_waited(BESIDE, "remove"));
    hub.fake.fail(BESIDE, "list", "it cannot be read");
    held.add_permits(9);
    assert!(ended(&hub.c, &hub.cookie, &job).is_some());
    assert_eq!(hub.has(), [users(false)]);
    assert_eq!(hub.row().as_deref(), Some("0 qa 0"));

    // The Hub's was there before.
    let hub_with_both = Hub::new(BESIDE, true);
    hub_with_both.put_row(true, true);
    let both = &hub_with_both;
    both.fake.put(BESIDE, found("jira", true, false));
    both.fake.fail(BESIDE, "set_on", "codex said no");
    let before = both.fake.calls().len();
    assert_eq!(both.settle().as_deref(), Some("codex said no"));
    let calls = both.changes(before);
    assert!(
        !calls.iter().any(|call| call.starts_with("remove")),
        "{calls:?}"
    );
    assert_eq!(both.has(), [users(true), ours(true)]);
    assert_eq!(both.row().as_deref(), Some("1 qa 1"));

    // It was installed before a stop: the row says that it was not there when the move began.
    hub = Hub::new(BESIDE, true);
    hub.put_row(true, false);
    let held = hub.fake.hold(BESIDE, "install_copy done");
    hub.try_again();
    wait_until("the copy", || {
        hub.fake.has_waited(BESIDE, "install_copy done")
    });
    hub.c.stop();
    held.add_permits(9);
    assert_eq!(hub.has(), [users(true), ours(true)]);
    hub.fake.fail(BESIDE, "set_on", "codex said no");
    hub.go_on();
    assert_eq!(hub.has(), [users(true)]);
    assert_eq!(hub.row(), None);

    // Only the user's own is left to remove.
    let hub = Hub::new(BESIDE, true);
    hub.put_row(true, false);
    hub.fake.fail(BESIDE, "remove_own", "it is in use");
    assert_eq!(hub.settle().as_deref(), Some("it is in use"));
    assert_eq!(hub.has(), [users(true), ours(true)]);
    assert_eq!(hub.row().as_deref(), Some("1 qa 0"));
    let left = json!({ "error": "it is in use" });
    assert_eq!(hub.pending(), left);
    hub.fake.mend(BESIDE, "remove_own");
    assert_eq!(hub.settle(), None);
    assert_eq!(hub.has(), [ours(true)]);
    assert_eq!(hub.row(), None);
}

#[test]
fn the_only_copy_left_is_not_removed() {
    // The user removed their own while the Hub's was installed.
    let hub = Hub::new(BESIDE, true);
    hub.put_row(true, false);
    let held = hub.fake.hold(BESIDE, "set_on");
    let job = hub.try_again();
    wait_until("the copy", || hub.fake.has_waited(BESIDE, "set_on"));
    hub.fake.with_only_ours(BESIDE, "jira");
    hub.fake.fail(BESIDE, "set_on", "codex said no");
    held.add_permits(9);
    assert!(ended(&hub.c, &hub.cookie, &job).is_some());
    assert_eq!(hub.has(), [ours(true)]);
    assert_eq!(hub.row().as_deref(), Some("1 qa 0"));

    // The store lost the plugin.
    for kind in [BESIDE, ONLY] {
        let mut hub = Hub::new(kind, true);
        hub.put_row(true, false);
        if kind == ONLY {
            hub.put_backup(&some_files());
            hub.fake.take(ONLY, "jira");
        } else {
            hub.fake.put(BESIDE, found("jira", true, true));
        }
        fs::remove_dir_all(store(&hub.c).join("plugins/jira")).unwrap();
        hub.go_on();
        assert_eq!(hub.has(), [users(true)], "{kind}");
        assert_eq!(hub.row(), None, "{kind}");
        hub.assert_backup(None);
    }
}

#[test]
fn an_agent_that_cannot_use_it_keeps_its_own() {
    for kind in [BESIDE, ONLY] {
        let hub = Hub::new(kind, true);
        write(&store(&hub.c), "plugins/jira/.mcp.json", MCP);
        hub.fake.cannot_use(kind, "odd");
        hub.put_row(true, false);
        let before = hub.fake.calls().len();
        let why = "This agent can't use this plugin's MCP server.";
        assert_eq!(hub.settle().as_deref(), Some(why), "{kind}");
        assert_eq!(hub.changes(before), [""; 0], "{kind}");
        assert_eq!(hub.has(), [users(true)], "{kind}");
        assert_eq!(hub.row(), None, "{kind}");
    }
}

#[test]
fn settles_a_move_of_the_only_copy() {
    for on in [true, false] {
        let hub = Hub::new(ONLY, on);
        hub.put_row(on, false);
        let before = hub.fake.calls().len();
        let held = hub.fake.hold(ONLY, "install_copy");
        let job = hub.try_again();
        wait_until("the backup", || hub.fake.has_waited(ONLY, "install_copy"));
        hub.assert_backup(Some(&some_files()));
        held.add_permits(9);
        assert_eq!(ended(&hub.c, &hub.cookie, &job), None);
        let set_on = format!("set_on jira {on}");
        assert_eq!(
            hub.changes(before),
            ["back_up jira", "install_copy jira", &set_on]
        );
        let expected = if on { vec![ours(true)] } else { vec![] };
        assert_eq!(hub.has(), expected);
        assert_eq!(hub.row(), None);
        hub.assert_backup(None);
        let folder = plugins_dir(&hub.c, "projects/on/jira/.agents/plugins/jira");
        assert_eq!(
            Marker::read(&folder),
            Marker::read(&store(&hub.c).join("plugins/jira"))
        );
    }
}

/// [`some_files`] without one of them, and with another one longer.
fn broken_files() -> [Files; 2] {
    let (mut fewer, mut longer) = (some_files(), some_files());
    fewer.remove("skills/a/SKILL.md").unwrap();
    longer.insert("plugin.json".into(), "{ }".into());
    [fewer, longer]
}

#[test]
fn a_move_of_the_only_copy_that_fails() {
    let hub = Hub::new(ONLY, true);
    let has_own = |what: &str| {
        assert_eq!(hub.has(), [users(true)], "{what}");
        assert_eq!(hub.fake.files(ONLY, "jira"), some_files(), "{what}");
        assert_eq!(hub.row(), None, "{what}");
        hub.assert_backup(None);
    };
    hub.put_row(true, false);
    hub.fake.fail(ONLY, "back_up", "there is a link in it");
    let before = hub.fake.calls().len();
    assert_eq!(hub.settle().as_deref(), Some("there is a link in it"));
    // Each of them twice, as a job tries again.
    assert_eq!(hub.changes(before), ["back_up jira"; 2]);
    has_own("no backup");
    hub.fake.mend(ONLY, "back_up");

    hub.fake.fail(ONLY, "install_copy", "agy said no");
    hub.put_row(true, false);
    let before = hub.fake.calls().len();
    assert_eq!(hub.settle().as_deref(), Some("agy said no"));
    let once = ["back_up jira", "install_copy jira", "compare jira"];
    assert_eq!(hub.changes(before), [once, once].concat());
    has_own("nothing broken");

    // What is there cannot be looked at, or is broken.
    let [fewer, longer] = broken_files();
    hub.fake.fail(ONLY, "compare", "it cannot be read");
    for (what, left) in [
        ("cannot be compared", Some(some_files())),
        ("a file less", Some(fewer.clone())),
        ("another size", Some(longer)),
        ("gone", None),
    ] {
        hub.fake.break_own(ONLY, left);
        hub.put_row(true, false);
        let before = hub.fake.calls().len();
        assert_eq!(hub.settle().as_deref(), Some("agy said no"), "{what}");
        let changes = hub.changes(before);
        let put_back = changes.iter().filter(|call| *call == "put_back jira");
        assert_eq!(put_back.count(), 2, "{what}: {changes:?}");
        has_own(what);
        hub.fake.mend(ONLY, "compare");
    }

    // Nor can it be put back.
    for (what, left) in [("a file less", Some(fewer)), ("gone", None)] {
        hub.fake.break_own(ONLY, left);
        hub.fake.fail(ONLY, "install_copy", "agy said no");
        hub.fake.fail(ONLY, "put_back", "nor this");
        hub.put_row(true, false);
        hub.settle().unwrap();
        assert_eq!(hub.row().as_deref(), Some("1  0"), "{what}");
        hub.assert_backup(Some(&some_files()));
        // That first, and nothing else.
        hub.fake.mend(ONLY, "install_copy");
        hub.fake.fail(ONLY, "put_back", "nor this");
        let why = "Your own copy couldn't be put back: nor this";
        assert_eq!(hub.settle().as_deref(), Some(why), "{what}");
        assert_eq!(hub.pending(), json!({ "error": why }));
        hub.fake.mend(ONLY, "put_back");
        hub.fake.fail(ONLY, "install_copy", "agy said no");
        let before = hub.fake.calls().len();
        hub.settle().unwrap();
        let changes = hub.changes(before);
        let first = changes.iter().find(|call| *call != "compare jira");
        assert_eq!(first.unwrap(), "put_back jira", "{what}");
        has_own(what);
    }
}

#[test]
fn a_list_that_cannot_be_read_after_a_failure() {
    let hub = Hub::new(ONLY, true);
    hub.put_row(true, false);
    hub.fake.break_own(ONLY, None);
    hub.fake.fail_times(ONLY, "install_copy", "agy said no", 1);
    let held = hub.fake.hold(ONLY, "install_copy");
    let job = hub.try_again();
    wait_until("the backup", || hub.fake.has_waited(ONLY, "install_copy"));
    hub.fake.fail_times(ONLY, "list", "it cannot be read", 1);
    let before = hub.fake.calls().len();
    held.add_permits(9);
    // The second try moves it.
    assert_eq!(ended(&hub.c, &hub.cookie, &job), None);
    assert_eq!(hub.changes(before)[0], "put_back jira");
    assert_eq!(hub.has(), [ours(true)]);
    hub.assert_backup(None);

    // Before anything is done there is only the reason to keep.
    let hub = Hub::new(ONLY, true);
    hub.put_row(true, false);
    hub.put_backup(&some_files());
    hub.fake.fail(ONLY, "list", "it cannot be read");
    let before = hub.fake.calls().len();
    assert_eq!(hub.settle().as_deref(), Some("it cannot be read"));
    assert_eq!(hub.changes(before), [""; 0]);
    assert_eq!(hub.row().as_deref(), Some("1  0"));
    hub.assert_backup(Some(&some_files()));
}

/// Stops the core when it comes to `cut`, and starts it again. `fails`: the Hub's copy cannot be
/// installed at first, and what is left of the user's own is broken.
fn stop_at(kind: &'static str, on: bool, cut: &str, fails: bool) {
    let what = format!("{kind} {on} {cut}");
    let mut hub = Hub::new(kind, on);
    hub.put_row(on, false);
    if fails {
        hub.fake.break_own(kind, None);
        hub.fake.fail_times(kind, "install_copy", "agy said no", 1);
    }
    let held = hub.fake.hold(kind, cut);
    hub.try_again();
    wait_until(&what, || hub.fake.has_waited(kind, cut));
    hub.c.stop();
    let is_backed_up = names_in(&hub.backup()) == ["plugin.json", "skills"];
    // Off is not installed there: then it is done.
    let is_done = kind == ONLY && !on && cut == "set_on done";
    assert!(!hub.has().is_empty() || is_backed_up || is_done, "{what}");
    held.add_permits(99);
    hub.go_on();
    let off = if kind == ONLY {
        vec![]
    } else {
        vec![ours(false)]
    };
    let moved = if on { vec![ours(true)] } else { off };
    // The user's own is back: whether it is moved then is all the same.
    let has = hub.has();
    // It is on then, too, and is moved so.
    let is_back = fails && has == [users(true)] && hub.fake.files(kind, "jira") == some_files();
    let is_moved = has == moved || (fails && has == [ours(true)]);
    assert!(is_moved || is_back, "{what}: {has:?}");
    assert_eq!(hub.row(), None, "{what}");
    hub.assert_backup(None);
    assert_eq!(jobs(&hub.c, &hub.cookie).is_empty(), !is_back, "{what}");
}

#[test]
fn a_move_goes_on_after_a_stop() {
    let beside = ["install_copy", "set_on", "remove_own"].map(|step| (BESIDE, step, false));
    let only = ["back_up", "install_copy", "set_on"].map(|step| (ONLY, step, false));
    let steps = [&beside[..], &only, &[(ONLY, "put_back", true)]].concat();
    std::thread::scope(|s| {
        for on in [true, false] {
            for part in steps.chunks(4) {
                s.spawn(move || {
                    for (kind, step, fails) in part {
                        stop_at(kind, on, step, *fails);
                        stop_at(kind, on, &format!("{step} done"), *fails);
                    }
                });
            }
        }
    });
}

#[test]
fn a_move_left_over_takes_the_new_content() {
    let hub = Hub::new(BESIDE, false);
    hub.put_row(false, false);
    hub.fake.fail(BESIDE, "remove_own", "it is in use");
    assert!(hub.settle().is_some());
    hub.fake.mend(BESIDE, "remove_own");
    let before = hub.fake.calls().len();
    let path = format!("{INSTALLED}/jira/update");
    let job = started(&browser(&hub.c, &hub.cookie, "POST", &path, Some("{}")));
    assert_eq!(ended(&hub.c, &hub.cookie, &job), None);
    assert_eq!(
        hub.changes(before),
        [
            "install_copy jira",
            "set_on jira false",
            "remove_own jira qa"
        ]
    );
    assert_eq!(hub.has(), [(true, "3.0.0".to_string(), false)]);
    assert_eq!(hub.row(), None);
}

#[test]
fn a_restart_keeps_the_backups() {
    let mut hub = Hub::new(ONLY, true);
    let left = hub.backup().with_file_name(".tmp-01A");
    let mut files = some_files();
    files.insert("mine.txt".into(), "changed".into());
    // The agent it was of is not in the Hub any more.
    let r = with_token(&hub.c, "DELETE", &format!("/api/agents/{}", hub.id), None);
    assert_eq!(r.status, 204, "{}", r.body);
    hub.put_backup(&files);
    write(&left, "plugin.json", "{}");
    hub.restart();
    hub.assert_backup(Some(&files));

    let mut hub = Hub::new(ONLY, true);
    hub.put_backup(&files);
    write(&hub.backup().with_file_name(".tmp-01A"), "x", "x");
    hub.fake.take(ONLY, "jira");
    hub.put_row(true, false);
    hub.go_on();
    assert_eq!(hub.has(), [users(true)]);
    assert_eq!(hub.fake.files(ONLY, "jira"), files);
    assert_eq!(hub.row(), None);
    hub.assert_backup(None);
}

const KINDS: [&str; 3] = ["claude", "codex", "agy"];

/// Agents `A` to `C`, of [`KINDS`], and a marketplace `qa` that offers `jira` 3.
struct Three {
    c: TestCore,
    cookie: String,
    fake: FakePlugins,
    ids: Vec<String>,
    repo: Repo,
    market: String,
}

impl Three {
    /// Each kind of `with_own` has `jira` 1 of the user's own, and whether that is on.
    fn new(with_own: &[(&str, bool)]) -> Three {
        Three::with(with_own, &[], |_| {})
    }

    fn with(
        with_own: &[(&str, bool)],
        more: &[(&str, &str)],
        configure: impl FnOnce(&mut TestCore),
    ) -> Three {
        let (c, cookie, fake, ids) = core_with_agents_and(&KINDS, configure);
        fake.turn_on_copies("codex");
        fake.have_one_per_name("agy");
        let mut files = vec![
            ("jira/skills/a/SKILL.md", SKILL),
            ("jira/.claude-plugin/plugin.json", r#"{"version":"3.0.0"}"#),
        ];
        files.extend(more);
        let repo = Repo::market(&c, "qa", &offering("qa", &["jira"]), &files);
        let market = add(&c, &cookie, &repo.url());
        for (kind, on) in with_own {
            let from = (*kind != "agy").then_some("qa");
            fake.put(kind, own("jira", from, "1.0.0", *on));
        }
        Three {
            c,
            cookie,
            fake,
            ids,
            repo,
            market,
        }
    }

    /// Puts version 2 in the store, as if it had been installed.
    fn install(&self) {
        let files = [
            ("skills/a/SKILL.md", SKILL),
            (".claude-plugin/plugin.json", &*versioned("2.0.0")),
        ];
        put_in_store(&self.c, &self.market, "jira", &files);
    }

    fn post(&self, agents: &[usize]) -> Resp {
        let ids: Vec<&String> = agents.iter().map(|at| &self.ids[*at]).collect();
        post_move(&self.c, &self.cookie, &self.market, "jira", json!(ids))
    }

    /// Moves it in the agents; how that failed.
    fn move_in(&self, agents: &[usize]) -> Option<Value> {
        ended(&self.c, &self.cookie, &started(&self.post(agents)))
    }

    /// `ours 3.0.0 true` for each copy of `jira` in `kind`.
    fn has(&self, kind: &str) -> Vec<String> {
        let mut plugins = self.fake.plugins(kind);
        plugins.retain(|p| p.name == "jira");
        let text = |p: Found| {
            let whose = if p.ours { "ours" } else { "own" };
            format!("{whose} {} {}", p.version.unwrap_or_default(), p.enabled)
        };
        plugins.into_iter().map(text).collect()
    }

    fn row(&self) -> Value {
        row(&list(&self.c, &self.cookie), "jira")
    }

    /// `move` of the only plugin of the user's own in the agent.
    fn to_move(&self, agent: usize) -> Value {
        let mut moves = moves(&self.c, &self.cookie, &self.ids[agent]);
        assert_eq!(moves.len(), 1, "{moves:?}");
        moves.remove(0)
    }

    /// Writes down that the user's own is to be moved in the agent, which did not have the Hub's.
    fn put_row(&self, at: usize, on: bool) {
        let from = if at == 2 { "" } else { "qa" };
        let sql = "INSERT INTO plugin_pending (agent_id, plugin, is_on, own, had_ours, error)
                   VALUES (?1, 'jira', ?2, ?3, 0, NULL)";
        let db = self.c.db();
        db.execute(sql, (&self.ids[at], on, from)).unwrap();
    }

    /// Leaves what a move leaves that could not read the agent's list: a row that says `on`, and
    /// the plugin in the store.
    fn fake_failed_list(&self, at: usize, on: bool) {
        self.install();
        self.put_row(at, on);
    }

    /// Starts the core again and waits for what it goes on with, which it tries once.
    fn go_on(&mut self) {
        self.c.restart();
        self.cookie = sign_in(&self.c);
        wait_until("the start to go on", || {
            let jobs = jobs(&self.c, &self.cookie);
            jobs.iter().all(|job| job["state"] == "failed")
        });
    }

    fn set_in_project(&self) {
        let sql = "INSERT INTO project_switches (kind, project_key, plugin, is_on)
                   VALUES ('claude', 'p', 'jira', 0)";
        self.c.db().execute(sql, []).unwrap();
    }

    fn count(&self, table: &str) -> i64 {
        let sql = format!("SELECT count(*) FROM {table}");
        self.c.db().query_row(&sql, [], |r| r.get(0)).unwrap()
    }

    fn backup(&self) -> PathBuf {
        plugins_dir(&self.c, "backup")
            .join(&self.ids[2])
            .join("jira")
    }

    /// Whether the folder that turns it on for a project is there.
    fn has_folder(&self) -> bool {
        plugins_dir(&self.c, "projects/on/jira").exists()
    }

    fn changes(&self) -> Vec<String> {
        let mut calls = self.fake.calls();
        calls.retain(|call| !call.ends_with(" list"));
        calls
    }

    /// Neither the store nor an agent has the Hub's, and nothing is left to do.
    fn assert_untouched(&self) {
        assert_eq!(names_in(&store(&self.c).join("plugins")), [""; 0]);
        for kind in KINDS {
            let has = self.has(kind);
            assert!(has.iter().all(|copy| copy.starts_with("own ")), "{has:?}");
        }
        assert_eq!(self.count("plugin_pending"), 0);
        assert!(names_in(&plugins_dir(&self.c, "work")).is_empty());
    }
}

fn post_move(c: &TestCore, cookie: &str, market: &str, plugin: &str, agents: Value) -> Resp {
    let body = json!({ "marketplace": market, "plugin": plugin, "agents": agents }).to_string();
    browser(c, cookie, "POST", MOVE, Some(&body))
}

const MOVE: &str = "/api/plugins/move";

/// `[[id, message], …]` of a job that failed in agents.
fn failures(failed: Option<Value>) -> Value {
    let failed = failed.unwrap();
    assert_eq!(failed["error"]["code"], "AGENTS_FAILED", "{failed}");
    let failures = failed["failures"].as_array().unwrap().iter();
    failures
        .map(|f| json!([f["agent"], f["message"]]))
        .collect()
}

#[test]
fn moves_to_the_hub() {
    let mut own = vec![("claude", true), ("agy", true)];
    // Codex has its own, which nobody asked to move, or gets the Hub's too.
    for has_own in [true, false] {
        if has_own {
            own.push(("codex", true));
        }
        let hub = Three::new(&own);
        own.pop_if(|(kind, _)| *kind == "codex");
        hub.set_in_project();
        // Nobody asked them: the job finds out which has one.
        assert_eq!(hub.to_move(0)["others"], json!([hub.ids[1], hub.ids[2]]));
        // The same agent twice is once.
        assert_eq!(hub.move_in(&[2, 0, 2]), None);
        assert_eq!(hub.has("claude"), ["ours 3.0.0 true"]);
        assert_eq!(hub.has("agy"), ["ours 3.0.0 true"]);
        let codex = if has_own {
            "own 1.0.0 true"
        } else {
            "ours 3.0.0 true"
        };
        assert_eq!(hub.has("codex"), [codex]);
        let is_changed = hub.changes().iter().any(|call| call.starts_with("codex"));
        assert_eq!(is_changed, !has_own);
        let row = hub.row();
        assert_eq!(row["installed"], true);
        assert_eq!(row["version"], "3.0.0");
        let left = match has_own {
            true => vec![movable(&hub.market, "jira", json!("3.0.0"), &[])],
            false => vec![],
        };
        assert_eq!(moves(&hub.c, &hub.cookie, &hub.ids[1]), left);
        assert_eq!(hub.count("project_switches"), 0);
        assert_eq!(hub.count("plugin_pending"), 0);
        assert!(hub.has_folder());
        assert!(!hub.backup().exists());
    }

    // What is off stays off, and an agent that has the Hub's too goes by that.
    let hub = Three::new(&[("claude", true), ("codex", false)]);
    let ours = Found {
        version: Some("3.0.0".into()),
        ..found("jira", true, false)
    };
    hub.fake.put("claude", ours);
    assert_eq!(hub.move_in(&[0, 1]), None);
    assert_eq!(hub.has("claude"), ["ours 3.0.0 false"]);
    assert_eq!(hub.has("codex"), ["ours 3.0.0 false"]);
}

#[test]
fn moves_to_the_installed_one() {
    let hub = Three::new(&[("claude", true), ("codex", false)]);
    hub.install();
    hub.fake.put("agy", found("jira", true, true));
    hub.set_in_project();
    let packed = || fs::read(store(&hub.c).join("plugins/jira/.alweice-hub.json")).unwrap();
    let before = packed();
    assert_eq!(hub.row()["update"]["version"], "3.0.0");
    assert_eq!(hub.move_in(&[0]), None);
    assert_eq!(hub.has("claude"), ["ours 2.0.0 true"]);
    assert_eq!(hub.has("codex"), ["own 1.0.0 false"]);
    assert_eq!(hub.fake.plugins("agy"), [found("jira", true, true)]);
    assert_eq!(packed(), before);
    assert_eq!(hub.count("project_switches"), 1);

    // Its marketplace does not offer it any more.
    hub.repo.offer(&offering("qa", &[]));
    let job = started(&refresh(&hub.c, &hub.cookie, &hub.market));
    assert_eq!(ended(&hub.c, &hub.cookie, &job), None);
    assert_eq!(hub.move_in(&[1]), None);
    assert_eq!(hub.has("codex"), ["ours 2.0.0 false"]);
}

/// `is_on own had_ours error` of what is left for the agent.
fn left_for(hub: &Three, at: usize) -> Option<String> {
    let sql = "SELECT group_concat(is_on || ' ' || coalesce(own, '-') || ' ' || had_ours || ' '
                   || coalesce(error, '-'))
               FROM plugin_pending WHERE agent_id = ?1";
    let id = &hub.ids[at];
    hub.c.db().query_row(sql, [id], |r| r.get(0)).unwrap()
}

#[test]
fn the_others_get_it_once_it_is_moved() {
    // Off where it was off, and on in the others.
    let hub = Three::new(&[("claude", false)]);
    let others = json!([hub.ids[1], hub.ids[2]]);
    assert_eq!(hub.to_move(0)["others"], others);
    // What is left of an earlier plugin of this name does not count.
    let sql = "INSERT INTO plugin_pending (agent_id, plugin, is_on, own, had_ours, error)
               VALUES (?1, 'jira', 0, NULL, 1, 'old')";
    hub.c.db().execute(sql, [&hub.ids[1]]).unwrap();
    let held = hub.fake.hold("claude", "install_copy");
    let id = started(&hub.post(&[0]));
    wait_until("claude", || hub.fake.has_waited("claude", "install_copy"));
    assert_eq!(left_for(&hub, 1).as_deref(), Some("1 - 0 -"));
    assert_eq!(left_for(&hub, 2).as_deref(), Some("1 - 0 -"));
    held.add_permits(9);
    assert_eq!(ended(&hub.c, &hub.cookie, &id), None);
    assert_eq!(hub.has("claude"), ["ours 3.0.0 false"]);
    assert_eq!(hub.has("codex"), ["ours 3.0.0 true"]);
    assert_eq!(hub.has("agy"), ["ours 3.0.0 true"]);
    assert_eq!(hub.count("plugin_pending"), 0);

    // It was in the store before: only what was asked for.
    let hub = Three::new(&[("claude", true)]);
    hub.install();
    assert_eq!(hub.to_move(0)["others"], json!([]));
    assert_eq!(hub.move_in(&[0]), None);
    assert_eq!(hub.has("claude"), ["ours 2.0.0 true"]);
    assert!(hub.has("codex").is_empty() && hub.has("agy").is_empty());
}

#[test]
fn the_others_get_nothing_when_nothing_is_moved() {
    let hub = Three::new(&[("claude", true)]);
    hub.fake.fail("claude", "install_copy", "claude said no");
    let why = json!([[hub.ids[0], "claude said no"]]);
    assert_eq!(failures(hub.move_in(&[0])), why);
    hub.assert_untouched();
    assert!(hub.has("codex").is_empty() && hub.has("agy").is_empty());
    assert!(
        hub.changes()
            .iter()
            .all(|call| { call.starts_with("claude ") || call.contains(" convert ") })
    );
}

#[test]
fn another_one_that_fails_can_be_tried_again() {
    let hub = Three::new(&[("claude", true)]);
    hub.fake
        .fail_times("codex", "install_copy", "codex said no", 2);
    let why = json!([[hub.ids[1], "codex said no"]]);
    assert_eq!(failures(hub.move_in(&[0])), why);
    assert_eq!(hub.has("claude"), ["ours 3.0.0 true"]);
    assert_eq!(hub.has("agy"), ["ours 3.0.0 true"]);
    assert!(hub.has("codex").is_empty());
    assert_eq!(left_for(&hub, 1).as_deref(), Some("1 - 0 codex said no"));
    let path = format!("{INSTALLED}/jira/agents/{}/settle", hub.ids[1]);
    let r = browser(&hub.c, &hub.cookie, "POST", &path, Some("{}"));
    assert_eq!(ended(&hub.c, &hub.cookie, &started(&r)), None);
    assert_eq!(hub.has("codex"), ["ours 3.0.0 true"]);
    assert_eq!(hub.count("plugin_pending"), 0);
}

#[test]
fn a_stop_does_not_keep_it_from_the_others() {
    // Before the first is moved, and before the next one has it.
    for cut in ["claude", "codex"] {
        let mut hub = Three::new(&[("claude", false)]);
        let held = hub.fake.hold(cut, "install_copy");
        started(&hub.post(&[0]));
        wait_until(cut, || hub.fake.has_waited(cut, "install_copy"));
        hub.c.stop();
        held.add_permits(9);
        hub.go_on();
        assert_eq!(hub.has("claude"), ["ours 3.0.0 false"], "{cut}");
        assert_eq!(hub.has("codex"), ["ours 3.0.0 true"], "{cut}");
        assert_eq!(hub.has("agy"), ["ours 3.0.0 true"], "{cut}");
        assert_eq!(hub.count("plugin_pending"), 0, "{cut}");
    }
}

#[test]
fn moves_that_are_refused() {
    let (c, cookie, fake, ids) = core_with_agents(&["claude", "codex"]);
    let names = ["jira", "extra", "taken", "nobody"];
    let mut files = names
        .map(|name| (format!("{name}/skills/a/SKILL.md"), SKILL))
        .to_vec();
    files.push(("extra/agents/x.md".into(), "x"));
    let files: Vec<(&str, &str)> = files.iter().map(|(path, text)| (&**path, *text)).collect();
    let repo = Repo::market(&c, "qa", &offering("qa", &names), &files);
    let market = add(&c, &cookie, &repo.url());
    put_in_store(&c, "01ANOTHER", "taken", &[("skills/a/SKILL.md", SKILL)]);
    for name in ["jira", "extra", "taken"] {
        fake.put("claude", own(name, Some("qa"), "1.0.0", true));
    }
    fake.put("codex", own("jira", Some("elsewhere"), "1.0.0", true));

    let all = json!(ids);
    for (market, plugin, agents, status, code) in [
        ("01NOSUCH", "jira", &all, 404, "NOT_FOUND"),
        (&market, "none", &all, 404, "NOT_FOUND"),
        (&market, "jira", &json!([]), 409, "NOTHING_TO_MOVE"),
        (
            &market,
            "jira",
            &json!(["01NOSUCH"]),
            409,
            "NOTHING_TO_MOVE",
        ),
        (&market, "jira", &json!([ids[1]]), 409, "NOTHING_TO_MOVE"),
        (&market, "nobody", &all, 409, "NOTHING_TO_MOVE"),
        (&market, "extra", &all, 409, "CANT_INSTALL"),
        (&market, "taken", &all, 409, "SAME_NAME"),
        (&market, "jira", &json!("x"), 400, "BAD_REQUEST"),
        (&market, "jira", &json!([ids[0], 1]), 400, "BAD_REQUEST"),
        (&market, "jira", &Value::Null, 400, "BAD_REQUEST"),
    ] {
        let r = post_move(&c, &cookie, market, plugin, agents.clone());
        assert_error(&r, status, code);
        if code == "NOTHING_TO_MOVE" {
            let message = r.json()["error"]["message"].clone();
            assert_eq!(message, "There is nothing to move.");
        }
    }
    for body in [
        "[]".to_string(),
        json!({ "marketplace": market, "plugin": "jira" }).to_string(),
        json!({ "marketplace": market, "agents": ids }).to_string(),
        json!({ "plugin": "jira", "agents": ids }).to_string(),
    ] {
        let r = browser(&c, &cookie, "POST", MOVE, Some(&body));
        assert_error(&r, 400, "BAD_REQUEST");
    }
    assert!(jobs(&c, &cookie).is_empty());
    assert!(fake.calls().iter().all(|call| call.ends_with(" list")));
}

#[test]
fn a_move_is_a_job() {
    let hub = Three::new(&[("claude", true), ("codex", true)]);
    let held = hub.fake.hold("claude", "install_copy");
    let id = started(&hub.post(&[0]));
    wait_until("claude", || hub.fake.has_waited("claude", "install_copy"));
    assert_eq!(
        jobs(&hub.c, &hub.cookie),
        [json!({
            "id": id, "kind": "move", "plugin": "jira", "marketplace": hub.market,
            "agent": null, "project": null, "url": null, "state": "running",
            "step": "moving",
            "error": null, "failures": [],
        })]
    );
    assert_eq!(started(&hub.post(&[0])), id);
    // It is not left undone while the job is about to do it.
    assert_eq!(hub.row()["agents"][0]["pending"], Value::Null);
    // Agy gets it too.
    assert_eq!(hub.count("plugin_pending"), 2);
    // Another agent is another job.
    let other = started(&hub.post(&[1]));
    assert_ne!(other, id);
    held.add_permits(9);
    assert_eq!(ended(&hub.c, &hub.cookie, &other), None);
    assert_eq!(hub.has("claude"), ["ours 3.0.0 true"]);
    assert_eq!(hub.has("codex"), ["ours 3.0.0 true"]);

    let (hub, _far, git) = far(&[]);
    git.hold();
    let held = hub.fake.hold("claude", "install_copy");
    let id = started(&hub.post(&[0]));
    let step = || job(&hub.c, &hub.cookie, &id).unwrap()["step"].clone();
    assert_eq!(step(), "downloading");
    git.go();
    wait_until("claude", || hub.fake.has_waited("claude", "install_copy"));
    assert_eq!(step(), "moving");
    held.add_permits(9);
    assert_eq!(ended(&hub.c, &hub.cookie, &id), None);
    assert_eq!(hub.has("claude").len(), 1);
    assert!(hub.has("claude")[0].starts_with("ours "));
}

/// [`Three`] with the user's own in `claude`, and `jira` in a repository of its own with these
/// files too.
fn far(more: &[(&str, &str)]) -> (Three, Repo, NotedGit) {
    let mut git = None;
    let hub = Three::with(&[("claude", true)], &[], |c| {
        let noted = NotedGit::new(c);
        c.git = Some(noted.path.clone());
        git = Some(noted);
    });
    let mut files = vec![("skills/a/SKILL.md", SKILL)];
    files.extend(more);
    let far = Repo::new(&hub.c, "far", &files);
    let mut offered = offering("qa", &["jira"]);
    offered["plugins"][0]["source"] = json!({ "source": "url", "url": far.url() });
    hub.repo.offer(&offered);
    let job = started(&refresh(&hub.c, &hub.cookie, &hub.market));
    assert_eq!(ended(&hub.c, &hub.cookie, &job), None);
    assert_eq!(hub.to_move(0)["unchecked"], true);
    (hub, far, git.unwrap())
}

#[test]
fn looks_again_before_moving() {
    let mut git = None;
    let hub = Three::with(
        &[("claude", true), ("codex", true), ("agy", true)],
        &[],
        |c| {
            let noted = NotedGit::new(c);
            c.git = Some(noted.path.clone());
            git = Some(noted);
        },
    );
    let git = git.unwrap();
    git.hold();
    started(&refresh(&hub.c, &hub.cookie, &hub.market));
    let id = started(&hub.post(&[0, 1, 2]));
    assert_eq!(job(&hub.c, &hub.cookie, &id).unwrap()["state"], "waiting");
    hub.fake.take("claude", "jira");
    hub.fake.take("agy", "jira");
    let other_hub = Found {
        from_other_hub: true,
        ..own("jira", None, "1.0.0", true)
    };
    hub.fake.put("agy", other_hub.clone());
    git.go();
    let expected = json!([
        [hub.ids[0], "Your own copy is not installed any more."],
        [hub.ids[2], "Installed by another Alweice Hub."],
    ]);
    let mut failed = failures(ended(&hub.c, &hub.cookie, &id));
    failed
        .as_array_mut()
        .unwrap()
        .sort_by_key(|f| f.to_string());
    assert_eq!(failed, expected);
    assert_eq!(hub.has("claude"), [""; 0]);
    assert_eq!(hub.has("codex"), ["ours 3.0.0 true"]);
    assert_eq!(hub.fake.plugins("agy"), [other_hub]);

    // An agent listed though it could not be moved, and one that cannot be read.
    let hub = Three::new(&[("codex", true)]);
    hub.fake
        .put("claude", own("jira", Some("elsewhere"), "1.0.0", true));
    hub.fake.fail("agy", "list", "agy cannot be read");
    let mut failed = failures(hub.move_in(&[0, 1, 2]));
    failed
        .as_array_mut()
        .unwrap()
        .sort_by_key(|f| f.to_string());
    let expected = json!([
        [hub.ids[0], "Installed from elsewhere."],
        [hub.ids[2], "agy cannot be read"],
    ]);
    assert_eq!(failed, expected);
    assert_eq!(hub.has("codex"), ["ours 3.0.0 true"]);
}

#[test]
fn a_move_that_ends_early() {
    let code = |failed: Option<Value>| failed.unwrap()["error"]["code"].clone();
    std::thread::scope(|s| {
        s.spawn(|| {
            let (hub, _far, _git) = far(&[("agents/x.md", "x")]);
            assert_eq!(code(hub.move_in(&[0])), "CANT_INSTALL");
            hub.assert_untouched();
        });
        s.spawn(|| {
            let (hub, far, _git) = far(&[]);
            fs::rename(&far.dir, hub.c.dir.path().join("away")).unwrap();
            assert_eq!(code(hub.move_in(&[0])), "DOWNLOAD_FAILED");
            hub.assert_untouched();
        });
        s.spawn(|| {
            let (hub, _far, _git) = far(&[(".mcp.json", MCP)]);
            hub.fake.cannot_use("claude", "odd");
            let why = "This agent can't use this plugin's MCP server.";
            let failed = failures(hub.move_in(&[0]));
            assert_eq!(failed, json!([[hub.ids[0], why]]));
            hub.assert_untouched();
            assert!(hub.changes().is_empty());
        });
    });
}

#[test]
fn nothing_moved_leaves_nothing() {
    let hub = Three::new(&[("codex", true), ("agy", true)]);
    for kind in ["codex", "agy"] {
        hub.fake.fail(kind, "install_copy", "it said no");
    }
    assert_eq!(failures(hub.move_in(&[1, 2])).as_array().unwrap().len(), 2);
    assert_eq!(hub.row()["installed"], false);
    assert!(!hub.has_folder());
    assert!(!hub.backup().exists());
    hub.assert_untouched();

    // It was installed before.
    hub.install();
    hub.set_in_project();
    failures(hub.move_in(&[1, 2]));
    assert_eq!(hub.row()["installed"], true);
    assert!(hub.has_folder());
    assert_eq!(hub.count("project_switches"), 1);
    assert_eq!(hub.has("codex"), ["own 1.0.0 true"]);

    // Something is still to be done: it can only be tried again while it is installed.
    let hub = Three::new(&[("agy", true)]);
    hub.fake.break_own("agy", None);
    hub.fake.fail("agy", "install_copy", "it said no");
    hub.fake.fail("agy", "put_back", "nor this");
    failures(hub.move_in(&[2]));
    assert_eq!(hub.row()["installed"], true);
    assert_eq!(hub.count("plugin_pending"), 1);
    assert_eq!(read_files(&hub.backup()), some_files());
}

#[test]
fn one_agent_does_not_stop_the_rest() {
    let everywhere = [("claude", true), ("codex", true), ("agy", true)];
    let hub = Three::new(&everywhere);
    hub.fake
        .fail_times("codex", "install_copy", "codex said no", 1);
    assert_eq!(hub.move_in(&[0, 1, 2]), None);
    for kind in KINDS {
        assert_eq!(hub.has(kind), ["ours 3.0.0 true"], "{kind}");
    }

    let hub = Three::new(&everywhere);
    hub.fake.fail_times(
        "codex",
        "install_copy",
        "codex said no to me@example.com",
        2,
    );
    let failed = hub.move_in(&[0, 1, 2]);
    let message = &failed.as_ref().unwrap()["error"]["message"];
    assert_eq!(message, "Couldn't change B");
    let why = json!([[hub.ids[1], "codex said no to [email]"]]);
    assert_eq!(failures(failed), why);
    assert_eq!(hub.has("claude"), ["ours 3.0.0 true"]);
    assert_eq!(hub.has("codex"), ["own 1.0.0 true"]);
    assert_eq!(hub.has("agy"), ["ours 3.0.0 true"]);
    assert_eq!(hub.count("plugin_pending"), 0);

    let hub = Three::new(&everywhere);
    hub.fake.break_own("agy", None);
    hub.fake.fail_times("agy", "install_copy", "agy said no", 1);
    hub.fake.fail_times("agy", "put_back", "nor this", 1);
    let why = json!([[hub.ids[2], "Your own copy was put back."]]);
    assert_eq!(failures(hub.move_in(&[0, 1, 2])), why);
    let mut of_agy = hub.changes();
    of_agy.retain(|call| call.starts_with("agy ") && !call.contains("convert"));
    assert_eq!(
        of_agy,
        [
            "agy back_up jira",
            "agy install_copy jira",
            "agy put_back jira",
            "agy put_back jira"
        ]
    );
    assert_eq!(hub.has("agy"), ["own 1.0.0 true"]);
    assert_eq!(hub.fake.files("agy", "jira"), some_files());
    assert_eq!(hub.has("claude"), ["ours 3.0.0 true"]);
    assert_eq!(hub.count("plugin_pending"), 0);
    assert!(!hub.backup().exists());
}

#[test]
fn an_update_left_undone_becomes_a_move() {
    let hub = Three::new(&[("codex", true)]);
    hub.install();
    hub.fake.put("codex", found("jira", true, true));
    // It was to be off, which the agent does not show yet.
    let sql = "INSERT INTO plugin_pending (agent_id, plugin, is_on, own, had_ours, error)
               VALUES (?1, 'jira', 0, NULL, 1, 'codex said no')";
    hub.c.db().execute(sql, [&hub.ids[1]]).unwrap();
    assert_eq!(hub.move_in(&[1]), None);
    assert_eq!(hub.has("codex"), ["ours 2.0.0 false"]);
    assert_eq!(hub.count("plugin_pending"), 0);
    assert_eq!(
        hub.changes(),
        [
            "codex install_copy jira",
            "codex set_on jira false",
            "codex remove_own jira qa"
        ]
    );
}

#[test]
fn an_update_left_undone_without_the_hubs_copy() {
    // Off says nothing of the user's own: the Hub's was not there, or it went since.
    for had_ours in [false, true] {
        for (kind, at) in [("agy", 2), ("codex", 1)] {
            let hub = Three::new(&[(kind, true)]);
            hub.install();
            let sql = "INSERT INTO plugin_pending (agent_id, plugin, is_on, own, had_ours, error)
                       VALUES (?1, 'jira', 0, NULL, ?2, 'it said no')";
            hub.c.db().execute(sql, (&hub.ids[at], had_ours)).unwrap();
            assert_eq!(hub.move_in(&[at]), None);
            assert_eq!(hub.has(kind), ["ours 2.0.0 true"], "{kind} {had_ours}");
            assert_eq!(hub.count("plugin_pending"), 0);
            assert!(!hub.backup().exists());
        }
    }
}

#[test]
fn an_earlier_backup_is_not_put_back() {
    let hub = Three::new(&[("agy", true)]);
    let old = [("plugin.json".to_string(), "old".to_string())].into();
    let put_old = |old: &Files| {
        for (rel, text) in old {
            write(&hub.backup(), rel, text);
        }
    };
    put_old(&old);
    hub.fake.break_own("agy", None);
    hub.fake.fail("agy", "install_copy", "agy said no");
    failures(hub.move_in(&[2]));
    assert_eq!(hub.fake.files("agy", "jira"), some_files());
    assert_eq!(hub.has("agy"), ["own 1.0.0 true"]);
    assert!(!hub.backup().exists());
    hub.fake.mend("agy", "install_copy");

    // Only Windows keeps a folder with an open file in it from being moved.
    if cfg!(windows) {
        put_old(&old);
        let open = fs::File::open(hub.backup().join("plugin.json")).unwrap();
        let before = hub.changes().len();
        let failed = failures(hub.move_in(&[2]));
        let why = failed[0][1].as_str().unwrap();
        assert!(
            why.starts_with("An earlier backup can't be deleted: "),
            "{why}"
        );
        assert_eq!(hub.changes().len(), before);
        assert_eq!(read_files(&hub.backup()), old);
        hub.assert_untouched();
        drop(open);
    }
    assert_eq!(hub.move_in(&[2]), None);
    assert_eq!(hub.has("agy"), ["ours 3.0.0 true"]);
}

#[test]
fn removing_gives_the_own_copy_back() {
    let hub = Three::new(&[("agy", true)]);
    hub.fake.break_own("agy", None);
    hub.fake.fail("agy", "install_copy", "agy said no");
    hub.fake.fail("agy", "put_back", "nor this");
    failures(hub.move_in(&[2]));
    let uninstall = || {
        let path = format!("{INSTALLED}/jira");
        let r = browser(&hub.c, &hub.cookie, "DELETE", &path, None);
        ended(&hub.c, &hub.cookie, &started(&r))
    };
    assert_eq!(failures(uninstall()), json!([[hub.ids[2], "nor this"]]));
    assert_eq!(hub.count("plugin_pending"), 1);
    assert_eq!(read_files(&hub.backup()), some_files());
    assert_eq!(hub.row()["installed"], true);

    // The agent's folder is gone: there is nowhere to put it.
    let folder = default_dir(&hub.c, "agy");
    fs::remove_dir_all(&folder).unwrap();
    let why = json!([[hub.ids[2], "Your own copy can't be put back."]]);
    assert_eq!(failures(uninstall()), why);
    assert_eq!(hub.count("plugin_pending"), 1);
    assert_eq!(read_files(&hub.backup()), some_files());
    fs::create_dir_all(&folder).unwrap();

    hub.fake.mend("agy", "put_back");
    let before = hub.fake.calls().len();
    assert_eq!(uninstall(), None);
    let calls = hub.fake.calls().split_off(before);
    let of_agy: Vec<&String> = calls.iter().filter(|c| c.starts_with("agy")).collect();
    assert_eq!(of_agy, ["agy list", "agy put_back jira", "agy list"]);
    assert_eq!(hub.has("agy"), ["own 1.0.0 true"]);
    assert_eq!(hub.fake.files("agy", "jira"), some_files());
    assert!(!hub.backup().exists());
    assert!(!hub.has_folder());
    hub.assert_untouched();
}

/// [`some_files`] of this version, and with this skill.
fn files_of(version: &str, skill: &str) -> Files {
    let mut files = some_files();
    files.insert("plugin.json".into(), versioned(version));
    files.insert("skills/a/SKILL.md".into(), skill.into());
    files
}

/// Nothing is left to do in agy but what a failed move of `jira` 1.0.0 backed up, and the user
/// has installed `version` of their own there since, with these files.
fn installed_since(version: &str, files: &Files) -> Three {
    let hub = Three::new(&[("agy", true)]);
    hub.fake
        .set_files("agy", "jira", files_of("1.0.0", "the first"));
    hub.fake.break_own("agy", None);
    hub.fake.fail("agy", "install_copy", "agy said no");
    hub.fake.fail("agy", "put_back", "nor this");
    failures(hub.move_in(&[2]));
    hub.fake.mend("agy", "install_copy");
    hub.fake.mend("agy", "put_back");
    assert_eq!(read_files(&hub.backup()), files_of("1.0.0", "the first"));
    hub.fake.put("agy", own("jira", None, version, true));
    hub.fake.set_files("agy", "jira", files.clone());
    hub
}

/// The calls that changed agy since the first `before`.
fn of_agy(hub: &Three, before: usize) -> Vec<String> {
    let mut calls = hub.changes().split_off(before);
    calls.retain(|call| call.starts_with("agy ") && !call.contains("convert"));
    calls
}

#[test]
fn a_newer_own_copy_is_moved_not_put_back() {
    let newer = files_of("5.0.0", "another one, which is newer");
    for restarts in [false, true] {
        let mut hub = installed_since("5.0.0", &newer);
        let before = hub.changes().len();
        let held = hub.fake.hold("agy", "install_copy");
        if restarts {
            hub.c.restart();
            hub.cookie = sign_in(&hub.c);
        } else {
            started(&browser(
                &hub.c,
                &hub.cookie,
                "POST",
                &settle_path(&hub),
                Some("{}"),
            ));
        }
        wait_until("agy", || hub.fake.has_waited("agy", "install_copy"));
        assert_eq!(read_files(&hub.backup()), newer);
        held.add_permits(9);
        wait_until("the job", || jobs(&hub.c, &hub.cookie).is_empty());
        assert_eq!(
            of_agy(&hub, before),
            [
                "agy compare jira",
                "agy back_up jira",
                "agy install_copy jira",
                "agy set_on jira true"
            ]
        );
        assert_eq!(hub.has("agy"), ["ours 3.0.0 true"]);
        assert_eq!(hub.count("plugin_pending"), 0);
        assert!(!hub.backup().exists());
    }

    // The Hub's cannot be installed: what comes back is the newer one.
    let hub = installed_since("5.0.0", &newer);
    hub.fake.fail("agy", "install_copy", "agy said no");
    let r = browser(&hub.c, &hub.cookie, "POST", &settle_path(&hub), Some("{}"));
    failures(ended(&hub.c, &hub.cookie, &started(&r)));
    assert_eq!(hub.has("agy"), ["own 5.0.0 true"]);
    assert_eq!(hub.fake.files("agy", "jira"), newer);

    // One of the same version is taken for a broken one.
    let hub = installed_since("1.0.0", &files_of("1.0.0", "broken"));
    let before = hub.changes().len();
    let r = browser(&hub.c, &hub.cookie, "POST", &settle_path(&hub), Some("{}"));
    // The second try of the job moves it, once it is back.
    assert_eq!(ended(&hub.c, &hub.cookie, &started(&r)), None);
    assert_eq!(
        of_agy(&hub, before)[..2],
        ["agy compare jira", "agy put_back jira"]
    );
    assert_eq!(hub.has("agy"), ["ours 3.0.0 true"]);
}

fn settle_path(hub: &Three) -> String {
    format!("{INSTALLED}/jira/agents/{}/settle", hub.ids[2])
}

#[test]
fn removing_leaves_a_newer_own_copy() {
    let first = files_of("1.0.0", "the first");
    let newer = files_of("5.0.0", "another one, which is newer");
    let broken = files_of("1.0.0", "broken");
    for (version, files, left, puts_back) in [
        ("5.0.0", &newer, &newer, false),
        ("1.0.0", &first, &first, false),
        ("1.0.0", &broken, &first, true),
    ] {
        let mut hub = installed_since(version, files);
        let before = hub.changes().len();
        let path = format!("{INSTALLED}/jira");
        let r = browser(&hub.c, &hub.cookie, "DELETE", &path, None);
        assert_eq!(ended(&hub.c, &hub.cookie, &started(&r)), None);
        let mut calls = vec!["agy compare jira"];
        calls.extend(puts_back.then_some("agy put_back jira"));
        assert_eq!(of_agy(&hub, before), calls);
        assert_eq!(hub.has("agy"), [format!("own {version} true")]);
        assert_eq!(&hub.fake.files("agy", "jira"), left);
        hub.assert_untouched();
        // Both versions are the user's to keep, and nothing puts the old one back.
        assert_eq!(hub.backup().exists(), version == "5.0.0");
        hub.c.restart();
        if version == "5.0.0" {
            assert_eq!(read_files(&hub.backup()), first);
        }
        assert_eq!(&hub.fake.files("agy", "jira"), left);
    }
}

#[test]
fn a_move_goes_by_what_the_user_has_now() {
    // Turned on, or replaced by a newer one that is, since the move failed.
    for has_backup in [true, false] {
        let mut hub = Three::new(&[("agy", false)]);
        hub.fake
            .set_files("agy", "jira", files_of("1.0.0", "the first"));
        if has_backup {
            hub.fake.break_own("agy", None);
            hub.fake.fail("agy", "install_copy", "agy said no");
            hub.fake.fail("agy", "put_back", "nor this");
            failures(hub.move_in(&[2]));
        } else {
            hub.fake_failed_list(2, false);
        }
        hub.fake.reset("agy");
        let newer = files_of("5.0.0", "another one, which is newer");
        hub.fake.put("agy", own("jira", None, "5.0.0", true));
        hub.fake.set_files("agy", "jira", newer);
        if has_backup {
            hub.go_on();
        } else {
            assert_eq!(hub.move_in(&[2]), None);
        }
        // Without a backup the store had it already.
        let version = if has_backup { "3.0.0" } else { "2.0.0" };
        assert_eq!(hub.has("agy"), [format!("ours {version} true")]);
        assert_eq!(hub.count("plugin_pending"), 0);
    }

    // Turned off since.
    for kind in ["claude", "codex"] {
        let at = KINDS.iter().position(|k| *k == kind).unwrap();
        let hub = Three::new(&[(kind, false)]);
        hub.fake_failed_list(at, true);
        // Neither the request nor the first try of the job can see that.
        hub.fake.fail_times(kind, "list", "it cannot be read", 2);
        let path = format!("{INSTALLED}/jira/agents/{}/settle", hub.ids[at]);
        let r = browser(&hub.c, &hub.cookie, "POST", &path, Some("{}"));
        assert_eq!(ended(&hub.c, &hub.cookie, &started(&r)), None);
        assert!(hub.has(kind)[0].starts_with("ours "), "{kind}");
        assert!(hub.has(kind)[0].ends_with(" false"), "{kind}");
    }
}

#[test]
fn a_second_try_goes_by_the_first() {
    // The user's own was off, and is on once it was put back.
    let hub = Three::new(&[("agy", false)]);
    hub.fake.break_own("agy", None);
    hub.fake.fail_times("agy", "install_copy", "agy said no", 1);
    let before = hub.changes().len();
    assert_eq!(hub.move_in(&[2]), None);
    assert_eq!(
        of_agy(&hub, before),
        [
            "agy back_up jira",
            "agy install_copy jira",
            "agy put_back jira",
            "agy back_up jira",
            "agy install_copy jira",
            "agy set_on jira false"
        ]
    );
    assert_eq!(hub.has("agy"), [""; 0]);

    // The first try finds a row that says otherwise.
    let hub = Three::new(&[("agy", false)]);
    hub.install();
    hub.put_row(2, true);
    hub.fake.break_own("agy", None);
    hub.fake.fail_times("agy", "install_copy", "agy said no", 1);
    let r = browser(&hub.c, &hub.cookie, "POST", &settle_path(&hub), Some("{}"));
    assert_eq!(ended(&hub.c, &hub.cookie, &started(&r)), None);
    assert_eq!(hub.has("agy"), [""; 0]);
}

#[test]
fn a_switch_during_a_move_has_the_last_word() {
    for on in [true, false] {
        // Beside the user's own, and with that only in the backup.
        let hub = Three::new(&[("codex", !on)]);
        hub.install();
        let ours = Found {
            version: Some("2.0.0".into()),
            ..found("jira", true, !on)
        };
        hub.fake.put("codex", ours);
        for at in [1, 2] {
            hub.put_row(at, !on);
        }
        for (rel, text) in files_of("1.0.0", "the first") {
            write(&hub.backup(), &rel, &text);
        }
        for at in [1, 2] {
            let path = format!("{INSTALLED}/jira/agents/{}", hub.ids[at]);
            let body = json!({ "on": on }).to_string();
            let r = browser(&hub.c, &hub.cookie, "PUT", &path, Some(&body));
            assert_eq!(ended(&hub.c, &hub.cookie, &started(&r)), None);
        }
        assert_eq!(hub.has("codex"), [format!("ours 2.0.0 {on}")]);
        let agy: &[&str] = if on { &["ours 2.0.0 true"] } else { &[] };
        assert_eq!(hub.has("agy"), agy);
        assert_eq!(hub.count("plugin_pending"), 0);
    }
}

/// How the backup in agy is next to the user's own there.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Backup {
    None,
    Same,
    /// Of another version.
    Older,
    /// Of the same version, with other content.
    Whole,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Action {
    TryAgain,
    Restart,
    MoveAgain,
    Remove,
}

/// Where a move that is not finished can be. `own` and `ours` are whether that copy is on.
#[derive(Debug, Clone, Copy)]
struct Cell {
    at: usize,
    own: Option<bool>,
    ours: Option<bool>,
    row: bool,
    backup: Backup,
    action: Action,
    installs: bool,
}

impl Cell {
    fn all() -> Vec<Cell> {
        let states = [Some(true), Some(false), None];
        let backups = [Backup::None, Backup::Same, Backup::Older, Backup::Whole];
        let actions = [
            Action::TryAgain,
            Action::Restart,
            Action::MoveAgain,
            Action::Remove,
        ];
        let mut cells = Vec::new();
        for at in [1, 2] {
            for (own, ours) in states.iter().flat_map(|a| states.map(|b| (*a, b))) {
                for backup in backups {
                    for row in [true, false] {
                        for action in actions {
                            for installs in [true, false] {
                                cells.push(Cell {
                                    at,
                                    own,
                                    ours,
                                    row,
                                    backup,
                                    action,
                                    installs,
                                });
                            }
                        }
                    }
                }
            }
        }
        cells.retain(Cell::can_be);
        cells
    }

    fn is_by_name(&self) -> bool {
        self.at == 2
    }

    fn can_be(&self) -> bool {
        let is_by_name = self.is_by_name();
        // It has one plugin of a name.
        let has_both = is_by_name && self.own.is_some() && self.ours.is_some();
        // Only such an agent has backups.
        let has_none_to_have = !is_by_name && self.backup != Backup::None;
        // Without the user's own there is nothing the backup could differ from.
        let differs_from_nothing =
            self.own.is_none() && [Backup::Older, Backup::Whole].contains(&self.backup);
        // Such a request is refused, as there is nothing to move.
        let is_refused = self.action == Action::MoveAgain && self.own.is_none();
        !(has_both || has_none_to_have || differs_from_nothing || is_refused)
    }

    /// The files of the user's own, wherever they are whole.
    fn own_files(&self) -> Files {
        match self.backup {
            Backup::Older => files_of("5.0.0", "another one, which is newer"),
            _ => files_of("1.0.0", "the first"),
        }
    }

    fn set_up(&self, hub: &Three) {
        let kind = KINDS[self.at];
        hub.fake.reset(kind);
        for table in ["plugin_pending", "plugin_settings"] {
            let sql = format!("DELETE FROM {table}");
            hub.c.db().execute(&sql, []).unwrap();
        }
        let _ = fs::remove_dir_all(plugins_dir(&hub.c, "backup"));
        if !store(&hub.c).join("plugins/jira").exists() {
            hub.install();
        }
        let from = (!self.is_by_name()).then_some("qa");
        if let Some(on) = self.own {
            let version = if self.backup == Backup::Older {
                "5.0.0"
            } else {
                "1.0.0"
            };
            hub.fake.put(kind, own("jira", from, version, on));
            let files = match self.backup {
                Backup::Whole => files_of("1.0.0", "broken"),
                _ => self.own_files(),
            };
            hub.fake.set_files(kind, "jira", files);
        }
        if let Some(on) = self.ours {
            hub.fake.put(
                kind,
                Found {
                    version: Some("2.0.0".into()),
                    packed: Marker::read(&store(&hub.c).join("plugins/jira")),
                    ..found("jira", true, on)
                },
            );
        }
        // The others lack nothing and have no old copy, or a start would go on to install it there.
        for other in ["claude", "codex"]
            .into_iter()
            .filter(|other| *other != kind)
        {
            if !hub.fake.plugins(other).iter().any(|p| p.ours) {
                let packed = Marker::read(&store(&hub.c).join("plugins/jira"));
                let there = found("jira", true, true);
                hub.fake.put(other, Found { packed, ..there });
            }
        }
        if self.backup != Backup::None {
            for (rel, text) in files_of("1.0.0", "the first") {
                write(&hub.backup(), &rel, &text);
            }
        }
        hub.put_row(self.at, self.row);
        if !self.installs {
            hub.fake.fail(kind, "install_copy", "it said no");
            hub.fake.break_own(kind, Some(files_of("1.0.0", "broken")));
        }
    }

    /// Whether it worked.
    fn act(&self, hub: &mut Three) -> bool {
        let id = &hub.ids[self.at];
        let r = match self.action {
            Action::Restart => {
                hub.go_on();
                return jobs(&hub.c, &hub.cookie).is_empty();
            }
            Action::TryAgain => {
                let path = format!("{INSTALLED}/jira/agents/{id}/settle");
                browser(&hub.c, &hub.cookie, "POST", &path, Some("{}"))
            }
            Action::MoveAgain => hub.post(&[self.at]),
            Action::Remove => {
                let path = format!("{INSTALLED}/jira");
                browser(&hub.c, &hub.cookie, "DELETE", &path, None)
            }
        };
        ended(&hub.c, &hub.cookie, &started(&r)).is_none()
    }

    fn check(&self, hub: &mut Three) {
        self.set_up(hub);
        let worked = self.act(hub);
        let kind = KINDS[self.at];
        let has = hub.fake.plugins(kind);
        let own = has.iter().find(|p| !p.ours);
        let ours = has.iter().find(|p| p.ours);
        let is_backed_up = hub.backup().exists();
        let what = format!("{self:?}: worked {worked}, {has:?}, backed up {is_backed_up}");

        // The user's own is the backup when what is in the agent is not whole, and as the row
        // says then; the Hub's goes by the row too.
        let is_in_agent = self.own.is_some() && self.backup != Backup::Whole;
        let is_to_be_on = match self.own {
            Some(on) if is_in_agent && self.ours.is_none() => on,
            _ => self.row,
        };
        if is_in_agent && self.own == Some(true) {
            assert!(!has.is_empty() || is_backed_up, "none left: {what}");
        }
        if !is_to_be_on {
            assert!(ours.is_none_or(|p| !p.enabled), "turned on: {what}");
            // Put back from the backup, it cannot be turned off again.
            let was_off = is_in_agent && self.own == Some(false);
            assert!(
                !was_off || own.is_none_or(|p| !p.enabled),
                "turned on: {what}"
            );
        }
        let had_own = self.own.is_some() || self.backup != Backup::None;
        if !worked && had_own {
            assert!(own.is_some() || is_backed_up, "lost: {what}");
        }
        // Whatever is in the agent is whole.
        if own.is_some() && self.is_by_name() {
            assert_eq!(hub.fake.files(kind, "jira"), self.own_files(), "{what}");
        }

        let is_left = hub.count("plugin_pending") > 0;
        if self.action == Action::Remove {
            assert!(worked && ours.is_none() && !is_left, "{what}");
            assert_eq!(own.is_some(), had_own, "{what}");
            // Two versions of the user's own: both are kept.
            assert_eq!(is_backed_up, self.backup == Backup::Older, "{what}");
        } else if worked {
            let is_not_installed = self.is_by_name() && !is_to_be_on;
            assert!(own.is_none() && !is_left && !is_backed_up, "{what}");
            assert_eq!(ours.is_none(), is_not_installed, "{what}");
            assert!(ours.is_none_or(|p| p.enabled == is_to_be_on), "{what}");
        } else {
            // A start tries once, and puts back what is not whole.
            let puts_back = self.action == Action::Restart && self.is_by_name();
            assert!(!self.installs || puts_back, "{what}");
        }
    }
}

/// Every place a move that is not finished can be at, and everything that can happen then.
#[test]
fn every_way_a_move_goes_on() {
    let cells = Cell::all();
    std::thread::scope(|s| {
        for part in cells.chunks(cells.len().div_ceil(6)) {
            s.spawn(move || {
                let mut hub = Three::new(&[]);
                hub.install();
                for cell in part {
                    cell.check(&mut hub);
                }
            });
        }
    });
}

#[test]
fn removing_leaves_another_hubs_copy() {
    let hub = Three::new(&[("agy", true)]);
    hub.fake.break_own("agy", None);
    hub.fake.fail("agy", "install_copy", "agy said no");
    hub.fake.fail("agy", "put_back", "nor this");
    failures(hub.move_in(&[2]));
    hub.fake.mend("agy", "put_back");
    let other_hub = Found {
        from_other_hub: true,
        ..own("jira", None, "9.0.0", true)
    };
    hub.fake.put("agy", other_hub.clone());
    let path = format!("{INSTALLED}/jira");
    let r = browser(&hub.c, &hub.cookie, "DELETE", &path, None);
    let why = json!([[hub.ids[2], "Installed by another Alweice Hub."]]);
    assert_eq!(failures(ended(&hub.c, &hub.cookie, &started(&r))), why);
    assert_eq!(hub.fake.plugins("agy"), [other_hub]);
    assert_eq!(hub.count("plugin_pending"), 1);
    assert_eq!(read_files(&hub.backup()), some_files());
}

#[test]
fn removing_calls_a_move_off() {
    // The user's own is still beside the Hub's in one agent, and another one fails to remove it,
    // or that one does itself.
    for failing in ["claude", "codex"] {
        let mut hub = Three::new(&[("claude", true), ("codex", true)]);
        hub.fake.fail("claude", "remove_own", "it is in use");
        failures(hub.move_in(&[0, 1]));
        assert_eq!(hub.count("plugin_pending"), 1);
        hub.fake.mend("claude", "remove_own");
        hub.fake.fail(failing, "remove", "it said no");
        let path = format!("{INSTALLED}/jira");
        let r = browser(&hub.c, &hub.cookie, "DELETE", &path, None);
        failures(ended(&hub.c, &hub.cookie, &started(&r)));
        assert_eq!(hub.count("plugin_pending"), 0, "{failing}");
        let has = hub.has("claude");
        assert_eq!(has[0], "own 1.0.0 true", "{failing}");
        assert_eq!(has.len(), if failing == "claude" { 2 } else { 1 });

        hub.c.restart();
        hub.cookie = sign_in(&hub.c);
        // It goes on removing, which fails again.
        wait_until("the start to go on", || {
            let jobs = jobs(&hub.c, &hub.cookie);
            jobs.iter().all(|job| job["state"] == "failed")
        });
        assert_eq!(hub.has("claude"), has, "{failing}");
    }
}

#[test]
fn on_another_machine() {
    let there = Three::new(&[("claude", true)]);
    let here = Three::new(&[("claude", true)]);
    connect_to(&here.c, "m1", &there.c);
    let calls = here.fake.calls();
    let body = json!({ "marketplace": there.market, "plugin": "jira", "agents": [there.ids[0]] });
    let body = body.to_string();
    let path = "/api/machines/m1/api/plugins/move";
    let r = with_token(&here.c, "POST", path, Some(&body));
    assert_error(&r, 403, "BROWSER_ONLY");
    assert!(jobs(&there.c, &there.cookie).is_empty());
    let r = browser(&here.c, &here.cookie, "POST", path, Some(&body));
    assert_eq!(ended(&there.c, &there.cookie, &started(&r)), None);
    assert_eq!(there.has("claude"), ["ours 3.0.0 true"]);
    assert_eq!(here.has("claude"), ["own 1.0.0 true"]);
    assert_eq!(here.fake.calls(), calls);
    here.assert_untouched();
}
