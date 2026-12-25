//! Moving plugins users installed in their agents themselves to the Hub (PRD-55). Marketplaces
//! are Git repositories on this machine and the agents' plugins are in memory
//! (`common::plugins`); no real CLI and no real account is ever touched.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::PathBuf;

use common::live::wait_until;
use common::machines::{browser, with_token};
use common::plugins::{
    FakePlugins, Files, INSTALLED, Repo, SKILL, add, core_with_agents, ended, found,
    install as put_in_store, jobs, list, marketplaces, names_in, own, plugins_dir, read_files,
    refresh, row, some_files, started, store, write,
};
use common::{TestCore, sign_in};
use hub_agent::plugins::{Found, Marker};
use serde_json::{Value, json};

const MCP: &str = r#"{"mcpServers":{"odd":{"command":"x"}}}"#;

/// A marketplace called `name` offering each of `plugins` from the folder of its name.
fn offering(name: &str, plugins: &[&str]) -> Value {
    let plugin = |name: &&str| json!({ "name": name, "source": format!("./{name}") });
    let plugins: Vec<Value> = plugins.iter().map(plugin).collect();
    json!({ "name": name, "plugins": plugins })
}

/// `move` of the plugin `name` in the list.
fn to_move(c: &TestCore, cookie: &str, name: &str) -> Value {
    row(&list(c, cookie), name)["move"].clone()
}

/// An agent of which the only thing to say is that its copy can be moved.
fn movable(id: &str, version: &str, from: &str) -> Value {
    json!({ "id": id, "version": version, "blocked": null, "from": from, "unknownSource": false,
            "savedData": false, "alsoHub": false, "stays": null })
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
    let agents = json!([
        movable(&ids[0], "1.12.1", "qa"),
        with(
            movable(&ids[1], "1.9.0", "team-tools"),
            json!({ "blocked": "other_source" })
        ),
    ]);
    assert_eq!(
        to_move(&c, &cookie, "jira"),
        json!({ "version": "1.13.0", "unchecked": false, "agents": agents })
    );

    fake.put("agy", own("far", Some("qa"), "3.0.0", true));
    assert_eq!(
        to_move(&c, &cookie, "far"),
        json!({ "version": null, "unchecked": true, "agents": [movable(&ids[2], "3.0.0", "qa")] })
    );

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
    assert_eq!(
        row(&listed, "jira")["move"],
        json!({ "version": "1.13.0", "unchecked": false, "agents": agents })
    );
}

#[test]
fn says_nothing_when_nothing_can_be_moved() {
    let (c, cookie, fake, _) = core_with_agents(&["claude", "agy"]);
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

    let listed = list(&c, &cookie);
    assert_eq!(row(&listed, "left")["agents"][0]["state"], "leftover");
    let plugins = listed["plugins"].as_array().unwrap();
    assert_eq!(plugins.len(), 5);
    for plugin in plugins {
        assert_eq!(plugin["move"], Value::Null, "{plugin}");
    }
}

#[test]
fn an_agent_that_does_not_say_where_it_came_from() {
    let (c, cookie, fake, ids) = core_with_agents(&["agy"]);
    fake.have_one_per_name("agy");
    for name in ["one", "two"] {
        let files = [("jira/skills/a/SKILL.md", SKILL)];
        let repo = Repo::market(&c, name, &offering(name, &["jira"]), &files);
        add(&c, &cookie, &repo.url());
    }
    fake.put("agy", own("jira", None, "1.0.0", true));
    let mut agent = with(
        movable(&ids[0], "1.0.0", ""),
        json!({ "from": null, "unknownSource": true }),
    );
    let listed = list(&c, &cookie);
    let rows = listed["plugins"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    for row in rows {
        assert_eq!(row["move"]["agents"], json!([agent]), "{row}");
    }

    // Another name to the store, and the same one to some file systems.
    fake.take("agy", "jira");
    fake.put("agy", own("Jira", None, "1.0.0", true));
    agent["blocked"] = json!("other_source");
    for row in list(&c, &cookie)["plugins"].as_array().unwrap() {
        assert_eq!(row["move"]["agents"], json!([agent]), "{row}");
    }
}

/// A core with one agent, whose marketplace `qa` offers `jira` with an MCP server.
fn one_agent() -> (TestCore, String, FakePlugins, String) {
    let (c, cookie, fake, ids) = core_with_agents(&["claude"]);
    let files = [("jira/skills/a/SKILL.md", SKILL), ("jira/.mcp.json", MCP)];
    let repo = Repo::market(&c, "qa", &offering("qa", &["jira"]), &files);
    add(&c, &cookie, &repo.url());
    (c, cookie, fake, ids[0].clone())
}

/// The only agent in `move` of `jira`.
fn only_agent(c: &TestCore, cookie: &str) -> Value {
    let agents = to_move(c, cookie, "jira")["agents"].clone();
    assert_eq!(agents.as_array().unwrap().len(), 1, "{agents}");
    agents[0].clone()
}

#[test]
fn why_an_agent_is_not_moved() {
    let (c, cookie, fake, _) = one_agent();
    let other_hub = Found {
        from_other_hub: true,
        ..own("jira", Some("alweice-hub-zq81"), "1.0.0", true)
    };
    fake.put("claude", other_hub.clone());
    assert_eq!(only_agent(&c, &cookie)["blocked"], "other_hub");
    fake.cannot_use("claude", "odd");
    assert_eq!(only_agent(&c, &cookie)["blocked"], "other_hub");
    fake.take("claude", "jira");
    fake.put("claude", own("jira", Some("qa"), "1.0.0", true));
    assert_eq!(only_agent(&c, &cookie)["blocked"], "cant_use");
    fake.put("claude", other_hub);
    assert_eq!(only_agent(&c, &cookie)["blocked"], "cant_use");
}

#[test]
fn several_copies_in_one_agent() {
    let (c, cookie, fake, id) = one_agent();
    fake.save_data("claude", "jira", "elsewhere");
    fake.put("claude", own("jira", Some("elsewhere"), "0.9.0", true));
    fake.put("claude", own("jira", Some("another"), "0.8.0", true));
    let blocked = with(
        movable(&id, "0.8.0", "another"),
        json!({ "blocked": "other_source" }),
    );
    assert_eq!(only_agent(&c, &cookie), blocked);

    fake.put("claude", own("jira", Some("qa"), "1.0.0", false));
    let agent = with(movable(&id, "1.0.0", "qa"), json!({ "stays": "another" }));
    assert_eq!(only_agent(&c, &cookie), agent);

    fake.save_data("claude", "jira", "qa");
    let market = marketplaces(&c)[0]["id"].as_str().unwrap().to_string();
    put_in_store(&c, &market, "jira", &[("skills/a/SKILL.md", SKILL)]);
    fake.put("claude", found("jira", true, true));
    let agent = with(agent, json!({ "savedData": true, "alsoHub": true }));
    assert_eq!(only_agent(&c, &cookie), agent);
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
    let left = json!({ "ownLeft": true, "error": "codex said no" });
    assert_eq!(hub.pending(), left);
    hub.fake.mend(BESIDE, "remove");
    hub.fake.mend(BESIDE, "set_on");
    assert_eq!(hub.settle(), None);
    assert_eq!(hub.has(), [ours(false)]);
    assert_eq!(hub.row(), None);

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
    let left = json!({ "ownLeft": true, "error": "it is in use" });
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
        assert_eq!(hub.pending(), json!({ "ownLeft": false, "error": why }));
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
    let is_back = fails && has == [users(on)] && hub.fake.files(kind, "jira") == some_files();
    assert!(has == moved || is_back, "{what}: {has:?}");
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
