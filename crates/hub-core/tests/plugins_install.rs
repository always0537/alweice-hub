//! `/api/plugins/installed*` (PRD-53): installing, switching and removing plugins. Marketplaces
//! are Git repositories on this machine and the agents' plugins are in memory
//! (`common::plugins`); no real CLI and no real account is ever touched.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::time::Duration;

use common::live::wait_until;
use common::machines::{browser, connect_to, eventually};
use common::plugins::{
    FakePlugins, INSTALLED, MARKETPLACES, Repo, SKILL, add, agent, assert_error, core_with,
    core_with_agents, default_dir, ended, file_url, found, gate, install as put_in_store, job,
    jobs, list, marketplaces, names_in, open, outside, plugins_dir, refresh, row, started, states,
    store, waiting_git, write,
};
use common::{Resp, TestCore, next, sign_in, try_connect};
use hub_platform::testing::write_fake_cli;
use serde_json::{Value, json};

const JIRA: (&str, &str) = ("jira/skills/a/SKILL.md", SKILL);
const MCP: &str = r#"{"mcpServers":{"odd":{"command":"x"}}}"#;

/// A marketplace called `name` offering each of `plugins` from the folder of its name.
fn offering(name: &str, plugins: &[&str]) -> Value {
    let plugin = |name: &&str| json!({ "name": name, "source": format!("./{name}") });
    let plugins: Vec<Value> = plugins.iter().map(plugin).collect();
    json!({ "name": name, "plugins": plugins })
}

/// Adds a marketplace called `name` that offers `jira`; its id.
fn add_jira(c: &TestCore, cookie: &str, name: &str) -> String {
    let repo = Repo::market(c, name, &offering(name, &["jira"]), &[JIRA]);
    add(c, cookie, &repo.url())
}

fn install(c: &TestCore, cookie: &str, marketplace: &str, plugin: &str) -> Resp {
    let body = json!({ "marketplace": marketplace, "plugin": plugin }).to_string();
    browser(c, cookie, "POST", INSTALLED, Some(&body))
}

fn switch(c: &TestCore, cookie: &str, plugin: &str, agent: &str, on: bool) -> Resp {
    let path = format!("{INSTALLED}/{plugin}/agents/{agent}");
    browser(
        c,
        cookie,
        "PUT",
        &path,
        Some(&json!({ "on": on }).to_string()),
    )
}

fn uninstall(c: &TestCore, cookie: &str, plugin: &str) -> Resp {
    browser(c, cookie, "DELETE", &format!("{INSTALLED}/{plugin}"), None)
}

/// Installs `jira` of the marketplace, which works.
fn install_jira(c: &TestCore, cookie: &str, marketplace: &str) {
    let id = started(&install(c, cookie, marketplace, "jira"));
    assert_eq!(ended(c, cookie, &id), None);
}

/// Every call so far that changes an agent.
fn changes(fake: &FakePlugins) -> Vec<String> {
    let mut calls = fake.calls();
    calls.retain(|call| !call.ends_with(" list"));
    calls
}

fn in_store(c: &TestCore) -> Vec<String> {
    names_in(&store(c).join("plugins"))
}

#[test]
fn installs_in_every_agent() {
    let (c, cookie, fake, ids) = core_with_agents(&["claude", "codex"]);
    let work = c.home().join(".claude-work");
    fs::create_dir(&work).unwrap();
    agent(&c, "claude", "C", Some(&work));
    let market = add_jira(&c, &cookie, "qa");
    let held = fake.hold("codex", "turn_on");

    // The name in another case is the same plugin.
    let id = started(&install(&c, &cookie, &market, "JIRA"));
    wait_until("codex to be asked", || {
        fake.calls()
            .contains(&"codex turn_on jira reinstall".into())
    });
    assert_eq!(
        jobs(&c, &cookie),
        [json!({
            "id": id, "kind": "install", "plugin": "jira", "marketplace": market,
            "agent": null, "project": null, "url": null, "state": "running",
            "step": "installing",
            "error": null, "failures": [],
        })]
    );
    held.add_permits(1);
    assert_eq!(ended(&c, &cookie, &id), None);

    // One after another, by name: `A`, `B`, `C`.
    assert_eq!(
        changes(&fake),
        [
            "claude turn_on jira reinstall",
            "codex turn_on jira reinstall",
            "claude turn_on jira reinstall"
        ]
    );
    let listed = list(&c, &cookie);
    assert_eq!(listed["agents"][0]["id"], ids[0].as_str());
    assert_eq!(row(&listed, "jira")["installed"], true);
    assert_eq!(states(&listed, "jira"), ["on", "on", "on"]);
    let folder = store(&c).join("plugins").join("jira");
    assert_eq!(
        fs::read_to_string(folder.join("skills/a/SKILL.md")).unwrap(),
        SKILL
    );
    let marker = fs::read(folder.join(".alweice-hub.json")).unwrap();
    let marker: Value = serde_json::from_slice(&marker).unwrap();
    let hub_id = hub_core::store::hub_id(&c.db()).unwrap().unwrap();
    assert_eq!(marker["content"].as_str().unwrap().len(), 64);
    assert_eq!(
        marker,
        json!({
            "plugin": "jira", "marketplace": market, "marketplaceName": "qa",
            "commit": marketplaces(&c)[0]["commit"], "packedAt": "2027-01-15T08:00:00Z",
            "hub": hub_id, "content": marker["content"],
        })
    );
    assert!(names_in(&plugins_dir(&c, "work")).is_empty());
}

#[test]
fn installs_that_are_refused() {
    let (c, cookie, fake, _) = core_with_agents(&["claude"]);
    let mut names = vec!["good", "own", "Taken", "with-agents", "empty", "broken"];
    names.extend(["needs-settings", "needs-others", "server", "npm"]);
    let mut market = offering("qa", &names);
    let plugins = market["plugins"].as_array_mut().unwrap();
    plugins[6]["userConfig"] = json!({ "token": {} });
    plugins[7]["dependencies"] = json!(["other"]);
    plugins[9]["source"] = json!({ "source": "npm", "package": "x" });
    let mut files: Vec<(String, &str)> = names
        .iter()
        .filter(|name| !["empty", "npm"].contains(name))
        .map(|name| (format!("{name}/skills/a/SKILL.md"), SKILL))
        .collect();
    files.push(("with-agents/agents/x.md".into(), "x"));
    files.push(("empty/README.md".into(), "x"));
    files.push(("broken/.claude-plugin/plugin.json".into(), "{"));
    files.push(("server/.mcp.json".into(), MCP));
    let files: Vec<(&str, &str)> = files.iter().map(|(path, text)| (&**path, *text)).collect();
    let id = add(&c, &cookie, &Repo::market(&c, "qa", &market, &files).url());
    put_in_store(&c, &id, "own", &[("skills/a/SKILL.md", SKILL)]);
    put_in_store(&c, "01ANOTHER", "taken", &[("skills/a/SKILL.md", SKILL)]);
    fake.put("claude", found("good", false, false));
    fake.cannot_use("claude", "odd");

    for body in ["[]", "{}", r#"{"marketplace":"x"}"#, r#"{"plugin":"x"}"#] {
        let r = browser(&c, &cookie, "POST", INSTALLED, Some(body));
        assert_error(&r, 400, "BAD_REQUEST");
    }
    for (market, name, status, code) in [
        ("01NOSUCH", "good", 404, "NOT_FOUND"),
        (&id, "none", 404, "NOT_FOUND"),
        (&id, "own", 409, "ALREADY_INSTALLED"),
        (&id, "OWN", 409, "ALREADY_INSTALLED"),
        (&id, "Taken", 409, "SAME_NAME"),
        (&id, "with-agents", 409, "CANT_INSTALL"),
        (&id, "needs-settings", 409, "CANT_INSTALL"),
        (&id, "needs-others", 409, "CANT_INSTALL"),
        (&id, "empty", 409, "CANT_INSTALL"),
        (&id, "npm", 409, "CANT_INSTALL"),
        (&id, "broken", 409, "CANT_INSTALL"),
        // Someone else's is there; its server does not load.
        (&id, "good", 409, "NO_AGENTS"),
        (&id, "server", 409, "NO_AGENTS"),
    ] {
        let r = install(&c, &cookie, market, name);
        assert_error(&r, status, code);
        let message = r.json()["error"]["message"].clone();
        match code {
            "ALREADY_INSTALLED" => assert_eq!(message, "This plugin is already installed."),
            "SAME_NAME" => assert_eq!(message, "Another plugin with this name is installed."),
            "CANT_INSTALL" => assert_eq!(message, "This plugin can't be installed."),
            "NO_AGENTS" => assert_eq!(message, "No agent can take this plugin."),
            _ => {}
        }
    }
    fs::remove_dir_all(c.bin()).unwrap();
    assert_error(&install(&c, &cookie, &id, "good"), 409, "NO_AGENTS");
    assert!(jobs(&c, &cookie).is_empty());
    assert!(changes(&fake).is_empty());
    assert_eq!(in_store(&c), ["own", "taken"]);
}

#[test]
fn skips_the_agents_that_cannot() {
    let (c, cookie, fake, ids) = core_with_agents(&["claude", "codex", "agy"]);
    let away = c.home().join(".claude-away");
    fs::create_dir(&away).unwrap();
    agent(&c, "claude", "D", Some(&away));
    fs::remove_dir(&away).unwrap();
    let files = [JIRA, ("jira/.mcp.json", MCP)];
    let repo = Repo::market(&c, "qa", &offering("qa", &["jira"]), &files);
    let market = add(&c, &cookie, &repo.url());
    fake.cannot_use("codex", "odd");
    fake.put("agy", found("jira", false, true));

    let id = started(&install(&c, &cookie, &market, "jira"));
    assert_eq!(ended(&c, &cookie, &id), None);
    assert_eq!(changes(&fake), ["claude turn_on jira reinstall"]);
    assert_eq!(
        states(&list(&c, &cookie), "jira"),
        ["on", "cant_use", "unknown", "unavailable"]
    );
    let theirs = outside(&c, &cookie, &ids[2])["plugins"].clone();
    assert_eq!(theirs[0]["name"], "jira");
    assert_eq!(theirs[0]["enabled"], true);
    assert_eq!(fake.plugins("agy"), [found("jira", false, true)]);
}

#[test]
fn one_agent_fails() {
    let (c, cookie, fake, ids) = core_with_agents(&["claude", "codex", "agy"]);
    let market = add_jira(&c, &cookie, "qa");
    fake.fail("codex", "turn_on", "codex said no to me@example.com");
    let id = started(&install(&c, &cookie, &market, "jira"));
    let failed = ended(&c, &cookie, &id).unwrap();
    assert_eq!(failed["state"], "failed");
    assert_eq!(failed["step"], Value::Null);
    assert_eq!(
        failed["error"],
        json!({ "code": "AGENTS_FAILED", "message": "Couldn't change B" })
    );
    assert_eq!(
        failed["failures"],
        json!([{ "agent": ids[1], "message": "codex said no to [email]" }])
    );
    let listed = list(&c, &cookie);
    assert_eq!(row(&listed, "jira")["installed"], true);
    assert_eq!(states(&listed, "jira"), ["on", "unknown", "on"]);
    assert_eq!(fake.ours("codex", "jira"), None);
}

#[test]
fn an_agent_that_cannot_be_read_is_tried() {
    let (c, cookie, fake, _) = core_with_agents(&["claude"]);
    let market = add_jira(&c, &cookie, "qa");
    fake.fail("claude", "list", "cannot read it");
    let id = started(&install(&c, &cookie, &market, "jira"));
    assert_eq!(ended(&c, &cookie, &id), None);
    assert_eq!(changes(&fake), ["claude turn_on jira reinstall"]);
}

#[test]
fn installs_again_after_the_store_lost_it() {
    let (c, cookie, fake, ids) = core_with_agents(&["claude"]);
    let market = add_jira(&c, &cookie, "qa");
    let id = started(&install(&c, &cookie, &market, "jira"));
    assert_eq!(ended(&c, &cookie, &id), None);
    fs::remove_dir_all(store(&c).join("plugins").join("jira")).unwrap();
    let listed = list(&c, &cookie);
    assert_eq!(row(&listed, "jira")["installed"], false);
    let theirs = outside(&c, &cookie, &ids[0])["plugins"].clone();
    assert_eq!(theirs[0]["name"], "jira");
    assert_eq!(theirs[0]["kind"], "leftover");

    let id = started(&install(&c, &cookie, &market, "jira"));
    assert_eq!(ended(&c, &cookie, &id), None);
    assert_eq!(changes(&fake), ["claude turn_on jira reinstall"; 2]);
    let listed = list(&c, &cookie);
    assert_eq!(row(&listed, "jira")["installed"], true);
    assert_eq!(states(&listed, "jira"), ["on"]);
}

#[test]
fn a_pack_that_fails() {
    let (c, cookie, fake, _) = core_with_agents(&["claude"]);
    let mut market = offering("qa", &["jira"]);
    market["plugins"][0]["skills"] = json!(["./more/a"]);
    let files = [JIRA, ("jira/more/a/SKILL.md", SKILL)];
    let market = add(&c, &cookie, &Repo::market(&c, "qa", &market, &files).url());
    let id = started(&install(&c, &cookie, &market, "jira"));
    let failed = ended(&c, &cookie, &id).unwrap();
    assert_eq!(
        failed["error"],
        json!({ "code": "INTERNAL", "message": "two skills are called a" })
    );
    assert_eq!(failed["failures"], json!([]));
    assert_eq!(row(&list(&c, &cookie), "jira")["installed"], false);
    assert!(in_store(&c).is_empty());
    assert!(changes(&fake).is_empty());
}

#[test]
fn the_same_install_twice() {
    let (c, cookie, fake, _) = core_with_agents(&["claude"]);
    let market = add_jira(&c, &cookie, "qa");
    let held = fake.hold("claude", "turn_on");
    let id = started(&install(&c, &cookie, &market, "jira"));
    // Also once it is in the store.
    wait_until("claude to be asked", || !changes(&fake).is_empty());
    assert_eq!(started(&install(&c, &cookie, &market, "jira")), id);
    assert_eq!(jobs(&c, &cookie).len(), 1);
    held.add_permits(9);
    assert_eq!(ended(&c, &cookie, &id), None);
    assert_eq!(changes(&fake).len(), 1);
    let r = install(&c, &cookie, &market, "jira");
    assert_error(&r, 409, "ALREADY_INSTALLED");
}

#[test]
fn the_same_name_twice() {
    let (c, cookie, fake, _) = core_with_agents(&["claude"]);
    let files = [JIRA, ("other/skills/a/SKILL.md", SKILL)];
    let repo = Repo::market(&c, "one", &offering("one", &["jira", "other"]), &files);
    let one = add(&c, &cookie, &repo.url());
    let two = add_jira(&c, &cookie, "two");
    // Keeps the two below waiting.
    let held = fake.hold("claude", "turn_on");
    started(&install(&c, &cookie, &one, "other"));
    let first = started(&install(&c, &cookie, &one, "jira"));
    let second = started(&install(&c, &cookie, &two, "jira"));
    assert_ne!(first, second);
    assert_eq!(job(&c, &cookie, &second).unwrap()["state"], "waiting");
    held.add_permits(9);
    let failed = ended(&c, &cookie, &second).unwrap();
    assert_eq!(
        failed["error"],
        json!({ "code": "SAME_NAME", "message": "Another plugin with this name is installed." })
    );
    assert_eq!(job(&c, &cookie, &first), None);
    let listed = list(&c, &cookie);
    let rows = listed["plugins"].as_array().unwrap();
    let is_installed = |market: &str| {
        let is_it = |row: &&Value| row["name"] == "jira" && row["marketplace"] == market;
        rows.iter().find(is_it).unwrap()["installed"] == true
    };
    assert!(is_installed(&one) && !is_installed(&two));
}

#[test]
fn an_install_that_takes_too_long() {
    let fake = FakePlugins::default();
    let (c, cookie) = core_with(|c| {
        c.plugin_drivers = Some(fake.drivers());
        c.plugin_job_limit = Some(Duration::from_secs(5));
    });
    for (kind, name) in [("claude", "A"), ("codex", "B")] {
        write_fake_cli(&c.bin(), kind, "1.0.0").unwrap();
        agent(&c, kind, name, None);
    }
    let market = add_jira(&c, &cookie, "qa");
    let held = fake.hold("codex", "turn_on");
    let id = started(&install(&c, &cookie, &market, "jira"));
    let failed = ended(&c, &cookie, &id).unwrap();
    assert_eq!(failed["error"]["code"], "TIMED_OUT");
    held.add_permits(9);
    let listed = list(&c, &cookie);
    assert_eq!(row(&listed, "jira")["installed"], true);
    assert_eq!(states(&listed, "jira"), ["on", "unknown"]);
    assert_eq!(fake.ours("codex", "jira"), None);

    let codex = listed["agents"][1]["id"].as_str().unwrap();
    let id = started(&switch(&c, &cookie, "jira", codex, true));
    assert_eq!(ended(&c, &cookie, &id), None);
    assert_eq!(states(&list(&c, &cookie), "jira"), ["on", "on"]);
}

/// A marketplace `qa` that offers each of these plugins from the repository its source names.
fn far(plugins: &[(&str, Value)]) -> Value {
    let plugin = |(name, source): &(&str, Value)| json!({ "name": name, "source": source, "description": "Far" });
    let plugins: Vec<Value> = plugins.iter().map(plugin).collect();
    json!({ "name": "qa", "plugins": plugins })
}

/// The commit in the marker file of the installed plugin `name`.
fn commit_of(c: &TestCore, name: &str) -> String {
    let marker = store(c)
        .join("plugins")
        .join(name)
        .join(".alweice-hub.json");
    let marker: Value = serde_json::from_slice(&fs::read(marker).unwrap()).unwrap();
    marker["commit"].as_str().unwrap().to_string()
}

#[test]
fn installs_from_another_repo() {
    let (mut c, _, fake, _) = core_with_agents(&["claude"]);
    let repo = Repo::new(
        &c,
        "far",
        &[
            ("skills/one/SKILL.md", SKILL),
            ("sub/dir/skills/deep/SKILL.md", SKILL),
        ],
    );
    let first = common::plugins::sh(&repo.dir, &["rev-parse", "HEAD"]);
    common::plugins::sh(&repo.dir, &["tag", "v1"]);
    let last = repo.commit(&[("skills/two/SKILL.md", SKILL)]);
    let url = repo.url();
    let source = |more: Value| {
        let mut source = json!({ "source": "url", "url": url });
        source
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        source
    };
    let market = far(&[
        ("newest", source(json!({}))),
        ("tagged", source(json!({ "ref": "v1" }))),
        ("fixed", source(json!({ "sha": first }))),
        (
            "deep",
            source(json!({ "source": "git-subdir", "path": "sub/dir" })),
        ),
    ]);
    c.git = Some(waiting_git(&c, &gate(&c)));
    open(&c);
    c.restart();
    let cookie = sign_in(&c);
    let market = add(&c, &cookie, &Repo::market(&c, "qa", &market, &[]).url());
    assert_eq!(row(&list(&c, &cookie), "newest")["install"], "unchecked");

    fs::remove_file(gate(&c)).unwrap();
    let held = fake.hold("claude", "turn_on");
    let id = started(&install(&c, &cookie, &market, "newest"));
    let step = || job(&c, &cookie, &id).map(|job| job["step"].clone());
    assert_eq!(step(), Some(json!("downloading")));
    open(&c);
    wait_until("claude to be asked", || !changes(&fake).is_empty());
    assert_eq!(step(), Some(json!("installing")));
    held.add_permits(9);
    assert_eq!(ended(&c, &cookie, &id), None);
    for name in ["tagged", "fixed", "deep"] {
        let id = started(&install(&c, &cookie, &market, name));
        assert_eq!(ended(&c, &cookie, &id), None, "{name}");
    }

    let listed = list(&c, &cookie);
    for (name, commit, skills) in [
        ("newest", &last, vec!["one", "two"]),
        ("tagged", &first, vec!["one"]),
        ("fixed", &first, vec!["one"]),
        ("deep", &last, vec!["deep"]),
    ] {
        assert_eq!(commit_of(&c, name), *commit, "{name}");
        let folder = store(&c).join("plugins").join(name);
        assert_eq!(names_in(&folder.join("skills")), skills, "{name}");
        let row = row(&listed, name);
        assert_eq!(row["installed"], true, "{name}");
        assert_eq!(row["install"], "yes", "{name}");
        assert_eq!(row["skills"], skills.len(), "{name}");
        assert_eq!(states(&listed, name), ["on"], "{name}");
    }
    assert!(names_in(&plugins_dir(&c, "work")).is_empty());
}

/// A core with one agent and the marketplace `qa` with `far`, whose files are `files` in a
/// repository of its own; the marketplace's id and both repositories.
fn core_with_far(files: &[(&str, &str)]) -> (TestCore, String, FakePlugins, String, [Repo; 2]) {
    let (c, cookie, fake, _) = core_with_agents(&["claude"]);
    let repo = Repo::new(&c, "far", files);
    let source = json!({ "source": "url", "url": repo.url() });
    let market = Repo::market(&c, "qa", &far(&[("far", source)]), &[]);
    let id = add(&c, &cookie, &market.url());
    (c, cookie, fake, id, [market, repo])
}

#[test]
fn what_was_found_is_kept() {
    let files = [
        ("skills/a/SKILL.md", SKILL),
        ("skills/b/SKILL.md", SKILL),
        ("agents/x.md", "x"),
    ];
    let (c, cookie, fake, market, [_, repo]) = core_with_far(&files);
    let id = started(&install(&c, &cookie, &market, "far"));
    let failed = ended(&c, &cookie, &id).unwrap();
    assert_eq!(
        failed["error"],
        json!({ "code": "CANT_INSTALL", "message": "This plugin can't be installed." })
    );
    let now = row(&list(&c, &cookie), "far");
    assert_eq!(now["install"], "extras");
    assert_eq!(now["extras"], json!(["agents"]));
    assert_eq!(now["skills"], 2);
    assert_eq!(now["mcpServers"], 0);
    assert_eq!(now["claudeOnlyText"], false);
    assert_eq!(now["description"], "Far");
    assert_eq!(now["installed"], false);

    // Known now: nothing is downloaded again.
    fs::rename(&repo.dir, repo.dir.with_extension("away")).unwrap();
    assert_error(&install(&c, &cookie, &market, "far"), 409, "CANT_INSTALL");
    assert_eq!(jobs(&c, &cookie), [failed]);
    assert!(changes(&fake).is_empty());
    assert!(in_store(&c).is_empty());
    assert!(names_in(&plugins_dir(&c, "work")).is_empty());
}

#[test]
fn another_repo_that_cannot_be_read() {
    let (mut c, cookie, fake, _) = core_with_agents(&["claude"]);
    let files = [
        ("good/skills/a/SKILL.md", SKILL),
        ("broken/skills/a/SKILL.md", SKILL),
        ("broken/.claude-plugin/plugin.json", "{"),
    ];
    let repo = Repo::new(&c, "far", &files);
    let at = |url: String, path: &str| json!({ "source": "git-subdir", "url": url, "path": path });
    let missing = file_url(&c.dir.path().join("none"));
    let market = far(&[
        ("good", at(repo.url(), "good")),
        ("gone", at(missing, "good")),
        ("no-folder", at(repo.url(), "no/such")),
        ("broken", at(repo.url(), "broken")),
    ]);
    let market = add(&c, &cookie, &Repo::market(&c, "qa", &market, &[]).url());
    let fails = |c: &TestCore, cookie: &str, name: &str| {
        let id = started(&install(c, cookie, &market, name));
        let failed = ended(c, cookie, &id).unwrap_or_else(|| panic!("{name} was installed"));
        assert_eq!(
            row(&list(c, cookie), name)["install"],
            "unchecked",
            "{name}"
        );
        assert!(names_in(&plugins_dir(c, "work")).is_empty(), "{name}");
        failed["error"].clone()
    };
    let gone = fails(&c, &cookie, "gone");
    assert_eq!(gone["code"], "DOWNLOAD_FAILED");
    assert_ne!(gone["message"], "");
    assert_eq!(
        fails(&c, &cookie, "no-folder"),
        json!({ "code": "INTERNAL", "message": "the plugin's folder does not exist" })
    );
    let broken = fails(&c, &cookie, "broken");
    assert_eq!(broken["code"], "INTERNAL");
    let message = broken["message"].as_str().unwrap();
    assert!(
        message.contains("plugin.json is not valid JSON"),
        "{message}"
    );

    c.git = Some(std::path::PathBuf::new());
    c.restart();
    let cookie = sign_in(&c);
    assert_eq!(
        fails(&c, &cookie, "good"),
        json!({ "code": "DOWNLOAD_FAILED", "message": "git not found" })
    );
    let checks = "SELECT COUNT(*) FROM plugin_checks";
    let checks: i64 = c.db().query_row(checks, [], |r| r.get(0)).unwrap();
    assert_eq!(checks, 0);
    assert!(changes(&fake).is_empty());
    assert!(in_store(&c).is_empty());
}

#[test]
fn a_download_that_takes_too_long_leaves_nothing() {
    let (mut c, _, _, market, _repos) = core_with_far(&[("skills/a/SKILL.md", SKILL)]);
    c.git = Some(waiting_git(&c, &gate(&c)));
    c.plugin_job_limit = Some(Duration::from_secs(1));
    c.restart();
    let cookie = sign_in(&c);
    let id = started(&install(&c, &cookie, &market, "far"));
    let failed = ended(&c, &cookie, &id).unwrap();
    assert_eq!(failed["error"]["code"], "TIMED_OUT");
    assert!(names_in(&plugins_dir(&c, "work")).is_empty());
    assert!(in_store(&c).is_empty());
}

#[test]
fn a_refresh_forgets_what_was_found() {
    let files = [("skills/a/SKILL.md", SKILL), ("agents/x.md", "x")];
    let (c, cookie, _, market, [repo, far]) = core_with_far(&files);
    let state = || row(&list(&c, &cookie), "far")["install"].clone();
    let install_far = || {
        let id = started(&install(&c, &cookie, &market, "far"));
        ended(&c, &cookie, &id)
    };
    let refresh = || {
        let id = started(&refresh(&c, &cookie, &market));
        ended(&c, &cookie, &id)
    };
    assert_eq!(install_far().unwrap()["error"]["code"], "CANT_INSTALL");
    assert_eq!(state(), "extras");
    // A new commit of the marketplace.
    repo.commit(&[("README.md", "x")]);
    assert_eq!(refresh(), None);
    assert_eq!(state(), "unchecked");
    assert_eq!(install_far().unwrap()["error"]["code"], "CANT_INSTALL");

    // The plugin is put right where it is kept; the marketplace has nothing new.
    fs::remove_dir_all(far.dir.join("agents")).unwrap();
    far.commit(&[]);
    let away = repo.dir.with_extension("away");
    fs::rename(&repo.dir, &away).unwrap();
    assert_eq!(refresh().unwrap()["error"]["code"], "DOWNLOAD_FAILED");
    assert_eq!(state(), "extras");
    let r = install(&c, &cookie, &market, "far");
    assert_error(&r, 409, "CANT_INSTALL");
    fs::rename(&away, &repo.dir).unwrap();
    let commit = marketplaces(&c)[0]["commit"].clone();
    assert_eq!(refresh(), None);
    assert_eq!(marketplaces(&c)[0]["commit"], commit);
    assert_eq!(state(), "unchecked");
    assert_eq!(install_far(), None);
    let installed = row(&list(&c, &cookie), "far");
    assert_eq!(installed["installed"], true);
    assert_eq!(installed["install"], "yes");

    // What is installed stays as it is, and is looked into again.
    assert_eq!(refresh(), None);
    let mut listed = Value::Null;
    eventually(Duration::from_secs(20), "the check to end", || {
        listed = list(&c, &cookie);
        listed["checks"] == json!([])
    });
    let now = row(&listed, "far");
    assert_eq!(now["install"], "yes");
    assert_eq!(now["update"], Value::Null);
    for field in ["installed", "version", "skills", "mcpServers", "agents"] {
        assert_eq!(now[field], installed[field], "{field}");
    }
    assert_eq!(states(&listed, "far"), ["on"]);
}

#[test]
fn no_agent_after_the_download() {
    let files = [("skills/a/SKILL.md", SKILL), (".mcp.json", MCP)];
    let (c, cookie, fake, market, _repos) = core_with_far(&files);
    fake.cannot_use("claude", "odd");
    assert_eq!(states(&list(&c, &cookie), "far"), ["unknown"]);
    let id = started(&install(&c, &cookie, &market, "far"));
    let failed = ended(&c, &cookie, &id).unwrap();
    assert_eq!(
        failed["error"],
        json!({ "code": "NO_AGENTS", "message": "No agent can take this plugin." })
    );
    assert_eq!(failed["failures"], json!([]));
    assert!(in_store(&c).is_empty());
    assert!(changes(&fake).is_empty());
    let listed = list(&c, &cookie);
    assert_eq!(row(&listed, "far")["install"], "yes");
    assert_eq!(row(&listed, "far")["mcpServers"], 1);
    assert_eq!(states(&listed, "far"), ["cant_use"]);
    // Now it is known before.
    assert_error(&install(&c, &cookie, &market, "far"), 409, "NO_AGENTS");
}

#[test]
fn a_restart_during_an_install() {
    let (mut c, cookie, fake, ids) = core_with_agents(&["claude", "codex", "agy"]);
    let market = add_jira(&c, &cookie, "qa");
    let held = fake.hold("codex", "turn_on");
    started(&install(&c, &cookie, &market, "jira"));
    wait_until("codex to be asked", || changes(&fake).len() == 2);
    c.restart();
    let cookie = sign_in(&c);
    held.add_permits(9);
    // The start may give the others what they lack, which leaves it off.
    wait_until("no job", || jobs(&c, &cookie).is_empty());
    let listed = list(&c, &cookie);
    assert_eq!(row(&listed, "jira")["installed"], true);
    assert_eq!(states(&listed, "jira"), ["on", "off", "off"]);
    for agent in &ids[1..] {
        let id = started(&switch(&c, &cookie, "jira", agent, true));
        assert_eq!(ended(&c, &cookie, &id), None);
    }
    assert_eq!(states(&list(&c, &cookie), "jira"), ["on", "on", "on"]);
}

#[test]
fn switches_one_agent() {
    let (c, cookie, fake, ids) = core_with_agents(&["claude", "codex"]);
    let manifest = |version: &str| json!({ "name": "jira", "version": version }).to_string();
    let first = manifest("1.0.0");
    let files = [JIRA, ("jira/.claude-plugin/plugin.json", first.as_str())];
    let repo = Repo::market(&c, "qa", &offering("qa", &["jira"]), &files);
    let market = add(&c, &cookie, &repo.url());
    install_jira(&c, &cookie, &market);
    // A newer one in the marketplace is not what is turned on.
    repo.commit(&[("jira/.claude-plugin/plugin.json", &manifest("2.0.0"))]);
    let id = started(&refresh(&c, &cookie, &market));
    assert_eq!(ended(&c, &cookie, &id), None);
    let index = store(&c).join(".claude-plugin").join("marketplace.json");
    let before = changes(&fake).len();

    let held = fake.hold("codex", "turn_off");
    let id = started(&switch(&c, &cookie, "JIRA", &ids[1], false));
    wait_until("codex to be asked", || changes(&fake).len() > before);
    assert_eq!(
        jobs(&c, &cookie),
        [json!({
            "id": id, "kind": "turn_off", "plugin": "jira", "marketplace": market,
            "agent": ids[1], "project": null, "url": null, "state": "running",
            "step": "changing",
            "error": null, "failures": [],
        })]
    );
    held.add_permits(1);
    assert_eq!(ended(&c, &cookie, &id), None);
    assert_eq!(states(&list(&c, &cookie), "jira"), ["on", "off"]);

    // Gone from the agent altogether, and an index that a stopped Hub left behind.
    let id = started(&switch(&c, &cookie, "jira", &ids[1], false));
    held.add_permits(1);
    assert_eq!(ended(&c, &cookie, &id), None);
    fake.take("codex", "jira");
    fs::write(&index, "{").unwrap();
    let held = fake.hold("codex", "turn_on");
    let id = started(&switch(&c, &cookie, "jira", &ids[1], true));
    wait_until("codex to be asked", || {
        changes(&fake).last().unwrap() == "codex turn_on jira"
    });
    let index: Value = serde_json::from_slice(&fs::read(&index).unwrap()).unwrap();
    assert_eq!(index["plugins"][0]["name"], "jira");
    held.add_permits(1);
    assert_eq!(ended(&c, &cookie, &id), None);
    assert_eq!(states(&list(&c, &cookie), "jira"), ["on", "on"]);
    assert_eq!(fake.plugins("codex")[0].version.as_deref(), Some("1.0.0"));
    assert_eq!(
        changes(&fake)[before..],
        [
            "codex turn_off jira",
            "codex turn_off jira",
            "codex turn_on jira"
        ]
    );
}

#[test]
fn switches_that_are_refused() {
    let (c, cookie, fake, ids) = core_with_agents(&["claude", "codex", "agy"]);
    let away = c.home().join(".claude-away");
    fs::create_dir(&away).unwrap();
    let away_id = agent(&c, "claude", "D", Some(&away));
    fs::remove_dir(&away).unwrap();
    let skill = ("skills/a/SKILL.md", SKILL);
    put_in_store(&c, "01GONE", "jira", &[skill, (".mcp.json", MCP)]);
    put_in_store(&c, "01GONE", "both", &[skill]);
    fake.cannot_use("claude", "odd");
    fake.put("codex", found("jira", false, true));
    fake.put("codex", found("both", false, true));
    fake.put("codex", found("both", true, true));

    let hint = list(&c, &cookie)["agents"][3]["reason"].clone();
    for body in ["[]", "{}", r#"{"on":"true"}"#, r#"{"on":1}"#] {
        let path = format!("{INSTALLED}/jira/agents/{}", ids[0]);
        let r = browser(&c, &cookie, "PUT", &path, Some(body));
        assert_error(&r, 400, "BAD_REQUEST");
    }
    for (plugin, agent) in [("none", ids[0].as_str()), ("jira", "01NOSUCH")] {
        let r = switch(&c, &cookie, plugin, agent, true);
        assert_error(&r, 404, "NOT_FOUND");
    }
    assert!(jobs(&c, &cookie).is_empty());

    // The rest is for the job to say.
    let theirs = fake.plugins("codex");
    let cant_use = json!("This agent can't use this plugin's MCP server.");
    let outside = json!("This plugin was installed outside the Hub.");
    for (agent, on, message) in [
        (&away_id, true, &hint),
        (&away_id, false, &hint),
        (&ids[0], true, &cant_use),
        (&ids[1], true, &outside),
        (&ids[1], false, &outside),
    ] {
        let id = started(&switch(&c, &cookie, "jira", agent, on));
        let failed = ended(&c, &cookie, &id).unwrap();
        assert_eq!(failed["error"]["code"], "AGENTS_FAILED");
        let expected = json!([{ "agent": agent, "message": message }]);
        assert_eq!(failed["failures"], expected);
    }
    assert_eq!(fake.plugins("codex"), theirs);
    assert_eq!(
        changes(&fake),
        ["codex turn_on jira", "codex turn_off jira"]
    );

    // Off is fine where on is not, and so is its own next to someone else's.
    for (plugin, agent) in [("jira", &ids[0]), ("both", &ids[1])] {
        let id = started(&switch(&c, &cookie, plugin, agent, false));
        assert_eq!(ended(&c, &cookie, &id), None);
    }
    assert_eq!(
        changes(&fake)[2..],
        ["claude turn_off jira", "codex turn_off both"]
    );
    // One that cannot be read is tried.
    fake.fail("agy", "list", "cannot read it");
    let id = started(&switch(&c, &cookie, "jira", &ids[2], true));
    assert_eq!(ended(&c, &cookie, &id), None);
    assert_eq!(changes(&fake)[4..], ["agy turn_on jira"]);
}

#[test]
fn a_switch_that_fails() {
    let (c, cookie, fake, ids) = core_with_agents(&["claude", "codex"]);
    let market = add_jira(&c, &cookie, "qa");
    install_jira(&c, &cookie, &market);
    fake.fail("codex", "turn_off", "codex said no");
    let id = started(&switch(&c, &cookie, "jira", &ids[1], false));
    let failed = ended(&c, &cookie, &id).unwrap();
    assert_eq!(
        failed["error"],
        json!({ "code": "AGENTS_FAILED", "message": "Couldn't change B" })
    );
    assert_eq!(
        failed["failures"],
        json!([{ "agent": ids[1], "message": "codex said no" }])
    );
    assert_eq!(failed["agent"], ids[1].as_str());
    assert_eq!(states(&list(&c, &cookie), "jira"), ["on", "on"]);
    // A switch in another agent leaves it, one in the same agent makes it old.
    let other = started(&switch(&c, &cookie, "jira", &ids[0], false));
    assert_eq!(ended(&c, &cookie, &other), None);
    assert_eq!(jobs(&c, &cookie), [failed]);
    fake.mend("codex", "turn_off");
    let held = fake.hold("codex", "turn_off");
    let again = started(&switch(&c, &cookie, "jira", &ids[1], false));
    let shown = jobs(&c, &cookie);
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert_eq!(shown[0]["id"], again.as_str());
    held.add_permits(1);
    assert_eq!(ended(&c, &cookie, &again), None);
}

#[test]
fn a_switch_makes_only_its_agents_failure_old() {
    let (c, cookie, fake, ids) = core_with_agents(&["claude", "codex"]);
    let market = add_jira(&c, &cookie, "qa");
    for kind in ["claude", "codex"] {
        fake.fail_times(kind, "turn_on", "it said no", 1);
    }
    let id = started(&install(&c, &cookie, &market, "jira"));
    let failed = ended(&c, &cookie, &id).unwrap();
    assert_eq!(failed["error"]["message"], "Couldn't change A, B");
    let switch_on = |agent: usize| {
        let id = started(&switch(&c, &cookie, "jira", &ids[agent], true));
        assert_eq!(ended(&c, &cookie, &id), None);
    };
    switch_on(0);
    let left = job(&c, &cookie, &id).unwrap();
    assert_eq!(left["error"]["message"], "Couldn't change B");
    let why = json!([{ "agent": ids[1], "message": "it said no" }]);
    assert_eq!(left["failures"], why);
    switch_on(1);
    assert!(jobs(&c, &cookie).is_empty());
}

#[test]
fn the_last_press_wins() {
    let (c, cookie, fake, ids) = core_with_agents(&["claude"]);
    put_in_store(&c, "01GONE", "jira", &[("skills/a/SKILL.md", SKILL)]);
    let held = fake.hold("claude", "turn_on");
    let press = |on: bool| started(&switch(&c, &cookie, "jira", &ids[0], on));
    let on = press(true);
    assert_eq!(press(true), on);
    let off = press(false);
    let on_again = press(true);
    assert_eq!(press(true), on_again);
    let shown: Vec<Value> = jobs(&c, &cookie)
        .iter()
        .map(|job| job["id"].clone())
        .collect();
    assert_eq!(shown, [on.as_str(), off.as_str(), on_again.as_str()]);
    held.add_permits(9);
    assert_eq!(ended(&c, &cookie, &on_again), None);
    assert!(jobs(&c, &cookie).is_empty());
    assert_eq!(
        changes(&fake),
        [
            "claude turn_on jira",
            "claude turn_off jira",
            "claude turn_on jira"
        ]
    );
    assert_eq!(states(&list(&c, &cookie), "jira"), ["on"]);
}

#[test]
fn a_press_asks_no_agent() {
    let (c, cookie, fake, ids) = core_with_agents(&["claude"]);
    put_in_store(&c, "01GONE", "jira", &[("skills/a/SKILL.md", SKILL)]);
    // A press would hang on the first, and the job hangs on the second.
    fake.hold("claude", "list");
    let held = fake.hold("claude", "turn_on");
    started(&switch(&c, &cookie, "jira", &ids[0], true));
    let last = started(&switch(&c, &cookie, "jira", &ids[0], false));
    held.add_permits(1);
    assert_eq!(ended(&c, &cookie, &last), None);
    // Nor does the job, when it works.
    assert_eq!(
        fake.calls(),
        ["claude turn_on jira", "claude turn_off jira"]
    );
}

#[test]
fn a_new_agent_starts_off() {
    let (c, cookie, fake, _) = core_with_agents(&["claude"]);
    let market = add_jira(&c, &cookie, "qa");
    install_jira(&c, &cookie, &market);
    write_fake_cli(&c.bin(), "codex", "1.0.0").unwrap();
    let new = agent(&c, "codex", "B", None);
    wait_until("codex to get it", || {
        changes(&fake).last().unwrap() == "codex set_on jira false"
    });
    wait_until("no job", || jobs(&c, &cookie).is_empty());
    assert_eq!(states(&list(&c, &cookie), "jira"), ["on", "off"]);
    let id = started(&switch(&c, &cookie, "jira", &new, true));
    assert_eq!(ended(&c, &cookie, &id), None);
    assert_eq!(states(&list(&c, &cookie), "jira"), ["on", "on"]);
}

#[test]
fn removes_from_every_agent() {
    let (c, cookie, fake, ids) = core_with_agents(&["claude", "codex", "agy"]);
    let market = add_jira(&c, &cookie, "qa");
    install_jira(&c, &cookie, &market);
    // Off counts too; one that has none is left alone.
    let id = started(&switch(&c, &cookie, "jira", &ids[1], false));
    assert_eq!(ended(&c, &cookie, &id), None);
    fake.take("agy", "jira");
    let before = changes(&fake).len();

    let held = fake.hold("codex", "remove");
    let id = started(&uninstall(&c, &cookie, "JIRA"));
    wait_until("codex to be asked", || {
        changes(&fake).last().unwrap() == "codex remove jira"
    });
    assert_eq!(started(&uninstall(&c, &cookie, "jira")), id);
    assert_eq!(
        jobs(&c, &cookie),
        [json!({
            "id": id, "kind": "remove", "plugin": "jira", "marketplace": market,
            "agent": null, "project": null, "url": null, "state": "running",
            "step": "removing",
            "error": null, "failures": [],
        })]
    );
    // The store is last.
    assert_eq!(in_store(&c), ["jira"]);
    held.add_permits(1);
    assert_eq!(ended(&c, &cookie, &id), None);
    assert_eq!(
        changes(&fake)[before..],
        ["claude remove jira", "codex remove jira"]
    );
    assert!(in_store(&c).is_empty());
    let listed = list(&c, &cookie);
    assert_eq!(row(&listed, "jira")["installed"], false);
    assert_eq!(row(&listed, "jira")["install"], "yes");
    assert_eq!(states(&listed, "jira"), ["unknown", "unknown", "unknown"]);
    for kind in ["claude", "codex", "agy"] {
        assert_eq!(fake.ours(kind, "jira"), None, "{kind}");
    }
    install_jira(&c, &cookie, &market);
}

#[test]
fn removes_that_are_refused() {
    let (c, cookie, fake, _) = core_with_agents(&["claude"]);
    add_jira(&c, &cookie, "qa");
    fake.put("claude", found("jira", false, true));
    for name in ["jira", "none", "..%2Fstore"] {
        assert_error(&uninstall(&c, &cookie, name), 404, "NOT_FOUND");
    }
    assert!(jobs(&c, &cookie).is_empty());
    assert!(changes(&fake).is_empty());
}

#[test]
fn a_remove_can_be_tried_again() {
    let (c, cookie, fake, ids) = core_with_agents(&["claude", "codex"]);
    let market = add_jira(&c, &cookie, "qa");
    install_jira(&c, &cookie, &market);
    fake.fail("claude", "remove", "claude said no");
    let id = started(&uninstall(&c, &cookie, "jira"));
    let failed = ended(&c, &cookie, &id).unwrap();
    assert_eq!(
        failed["error"],
        json!({ "code": "AGENTS_FAILED", "message": "Couldn't change A" })
    );
    assert_eq!(
        failed["failures"],
        json!([{ "agent": ids[0], "message": "claude said no" }])
    );
    let listed = list(&c, &cookie);
    assert_eq!(row(&listed, "jira")["installed"], true);
    assert_eq!(fake.ours("claude", "jira"), Some(true));
    assert_eq!(fake.ours("codex", "jira"), None);

    fake.mend("claude", "remove");
    let id = started(&uninstall(&c, &cookie, "jira"));
    assert_eq!(ended(&c, &cookie, &id), None);
    assert!(jobs(&c, &cookie).is_empty());
    assert!(in_store(&c).is_empty());
    assert!(fake.plugins("claude").is_empty());
}

#[test]
fn removes_only_what_the_hub_installed() {
    let (c, cookie, fake, ids) = core_with_agents(&["claude", "codex", "agy"]);
    put_in_store(&c, "01GONE", "jira", &[("skills/a/SKILL.md", SKILL)]);
    let away = c.home().join(".claude-away");
    fs::create_dir(&away).unwrap();
    agent(&c, "claude", "D", Some(&away));
    fs::remove_dir(&away).unwrap();
    // Next to its own; without one of its own; and `D` is of the same kind as `A`.
    fake.put("claude", found("jira", false, true));
    fake.put("claude", found("jira", true, true));
    fake.put("codex", found("jira", false, true));
    // None of them needs a CLI to say what it has.
    fs::remove_dir_all(c.bin()).unwrap();
    fake.fail("agy", "list", "agy is not there");

    let id = started(&uninstall(&c, &cookie, "jira"));
    let failed = ended(&c, &cookie, &id).unwrap();
    assert_eq!(failed["error"]["code"], "AGENTS_FAILED");
    assert_eq!(
        failed["failures"],
        json!([{ "agent": ids[2], "message": "agy is not there" }])
    );
    assert_eq!(changes(&fake), ["claude remove jira"]);
    assert_eq!(row(&list(&c, &cookie), "jira")["installed"], true);

    fake.mend("agy", "list");
    let id = started(&uninstall(&c, &cookie, "jira"));
    assert_eq!(ended(&c, &cookie, &id), None);
    assert_eq!(changes(&fake), ["claude remove jira"]);
    assert!(in_store(&c).is_empty());
    for kind in ["claude", "codex"] {
        assert_eq!(fake.plugins(kind), [found("jira", false, true)]);
    }
}

/// A newer Hub may have put it there, and this one cannot tell.
#[test]
fn a_kind_this_version_does_not_have_stops_a_remove() {
    let (c, cookie, _, _) = core_with_agents(&["claude"]);
    put_in_store(&c, "01GONE", "jira", &[("skills/a/SKILL.md", SKILL)]);
    c.db()
        .execute(
            "INSERT INTO agents (id, kind, dir, dir_key, name, name_key)
             VALUES ('01E', 'newer', NULL, '', 'E', 'e')",
            [],
        )
        .unwrap();
    let id = started(&uninstall(&c, &cookie, "jira"));
    let failed = ended(&c, &cookie, &id).unwrap();
    assert_eq!(failed["failures"][0]["agent"], "01E");
    assert_ne!(failed["failures"][0]["message"], "");
    assert_eq!(in_store(&c), ["jira"]);
}

#[test]
fn what_waited_for_a_remove() {
    let (c, cookie, fake, ids) = core_with_agents(&["claude"]);
    let market = add_jira(&c, &cookie, "qa");
    install_jira(&c, &cookie, &market);
    let held = fake.hold("claude", "remove");
    started(&uninstall(&c, &cookie, "jira"));
    for on in [false, true] {
        let r = switch(&c, &cookie, "jira", &ids[0], on);
        assert_error(&r, 409, "PLUGIN_REMOVING");
    }
    let again = started(&uninstall(&c, &cookie, "jira"));
    // The first is still the last remove.
    assert_eq!(jobs(&c, &cookie)[0]["id"], again.as_str());
    held.add_permits(9);
    assert_eq!(ended(&c, &cookie, &again), None);
    assert_eq!(
        changes(&fake),
        ["claude turn_on jira reinstall", "claude remove jira"]
    );
}

#[test]
fn a_plugin_gone_from_its_marketplace() {
    let (c, cookie, _, ids) = core_with_agents(&["claude"]);
    let repo = Repo::market(&c, "qa", &offering("qa", &["jira"]), &[JIRA]);
    let market = add(&c, &cookie, &repo.url());
    install_jira(&c, &cookie, &market);
    repo.offer(&offering("qa", &[]));
    let id = started(&refresh(&c, &cookie, &market));
    assert_eq!(ended(&c, &cookie, &id), None);

    for (on, state) in [(false, "off"), (true, "on")] {
        let id = started(&switch(&c, &cookie, "jira", &ids[0], on));
        assert_eq!(ended(&c, &cookie, &id), None);
        let listed = list(&c, &cookie);
        assert_eq!(row(&listed, "jira")["installed"], true);
        assert_eq!(states(&listed, "jira"), [state]);
    }
    let id = started(&uninstall(&c, &cookie, "jira"));
    assert_eq!(ended(&c, &cookie, &id), None);
    assert_eq!(list(&c, &cookie)["plugins"], json!([]));
}

#[test]
fn a_marketplace_with_work_stays() {
    let (c, cookie, fake, ids) = core_with_agents(&["claude"]);
    let market = add_jira(&c, &cookie, "qa");
    let other = add_jira(&c, &cookie, "other");
    let path = format!("{MARKETPLACES}/{market}");
    let remove_market = || browser(&c, &cookie, "DELETE", &path, None);
    let actions: [(&str, &dyn Fn() -> Resp); 3] = [
        ("turn_on", &|| install(&c, &cookie, &market, "jira")),
        ("turn_off", &|| switch(&c, &cookie, "jira", &ids[0], false)),
        ("remove", &|| uninstall(&c, &cookie, "jira")),
    ];
    for (method, act) in actions {
        let held = fake.hold("claude", method);
        let id = started(&act());
        assert_error(&remove_market(), 409, "BUSY");
        held.add_permits(9);
        assert_eq!(ended(&c, &cookie, &id), None, "{method}");
    }
    // Another marketplace's work does not matter.
    let held = fake.hold("claude", "turn_on");
    let id = started(&install(&c, &cookie, &other, "jira"));
    assert_eq!(remove_market().status, 204);
    held.add_permits(9);
    assert_eq!(ended(&c, &cookie, &id), None);
}

#[test]
fn on_another_machine() {
    let (a, cookie, on_a, _) = core_with_agents(&["claude"]);
    let (b, b_cookie, on_b, ids) = core_with_agents(&["claude", "codex"]);
    let repo = Repo::market(&b, "qa", &offering("qa", &["jira"]), &[JIRA]);
    add(&a, &cookie, &repo.url());
    let market = add(&b, &b_cookie, &repo.url());
    let bearer = a.bearer();
    let auth = [("Authorization", bearer.as_str())];
    let mut socket = try_connect(&a, "since=0&m=", &auth).unwrap();
    connect_to(&a, "m1", &b);
    while next(&mut socket)["type"] != "machine.resync" {}

    // Each through `a`: the job is `b`'s, and its end is heard at `a`.
    let mut run = |method: &str, path: &str, body: Option<Value>| {
        let body = body.map(|body| body.to_string());
        let there = format!("/api/machines/m1/api/plugins/installed{path}");
        let id = started(&browser(&a, &cookie, method, &there, body.as_deref()));
        assert_eq!(ended(&b, &b_cookie, &id), None);
        loop {
            let event = next(&mut socket);
            if event["type"] == "plugins.changed" {
                assert_eq!(event["machine"], "m1");
                if event["data"]["done"] == true {
                    break;
                }
            }
        }
        let there = "/api/machines/m1/api/plugins/hub";
        let listed = browser(&a, &cookie, "GET", there, None).json();
        assert_eq!(listed["jobs"], json!([]));
        states(&listed, "jira")
    };
    let jira = json!({ "marketplace": market, "plugin": "jira" });
    assert_eq!(run("POST", "", Some(jira)), ["on", "on"]);
    assert_eq!(in_store(&b), ["jira"]);
    let codex = format!("/jira/agents/{}", ids[1]);
    assert_eq!(
        run("PUT", &codex, Some(json!({ "on": false }))),
        ["on", "off"]
    );
    assert_eq!(run("DELETE", "/jira", None), ["unknown", "unknown"]);
    assert!(in_store(&b).is_empty());
    assert_eq!(
        changes(&on_b),
        [
            "claude turn_on jira reinstall",
            "codex turn_on jira reinstall",
            "codex turn_off jira",
            "claude remove jira",
            "codex remove jira"
        ]
    );

    assert!(on_a.calls().is_empty());
    assert!(in_store(&a).is_empty());
    assert!(jobs(&a, &cookie).is_empty());
}

#[test]
fn a_failure_outlives_what_waited_for_another_agent() {
    let (c, cookie, fake, ids) = core_with_agents(&["claude", "codex"]);
    put_in_store(&c, "01GONE", "jira", &[("skills/a/SKILL.md", SKILL)]);
    fake.fail("claude", "turn_on", "claude said no");
    let held = fake.hold("claude", "turn_on");
    let press = |agent: usize, on: bool| started(&switch(&c, &cookie, "jira", &ids[agent], on));
    let failing = press(0, true);
    let other = press(1, true);
    held.add_permits(1);
    let failed = ended(&c, &cookie, &failing).unwrap();
    assert_eq!(failed["failures"][0]["message"], "claude said no");
    assert_eq!(ended(&c, &cookie, &other), None);
    assert_eq!(jobs(&c, &cookie), [failed]);

    // One that waited for the same agent does make it old.
    press(0, true);
    let off = press(0, false);
    held.add_permits(1);
    assert_eq!(ended(&c, &cookie, &off), None);
    assert!(jobs(&c, &cookie).is_empty());
}

#[test]
fn an_agent_whose_default_folder_is_gone_does_not_stop_a_remove() {
    let (c, cookie, fake, _) = core_with_agents(&["claude", "codex"]);
    put_in_store(&c, "01GONE", "jira", &[("skills/a/SKILL.md", SKILL)]);
    fake.put("codex", found("jira", true, true));
    fake.fail("claude", "list", "claude not found");
    fs::remove_dir_all(c.bin()).unwrap();
    let id = started(&uninstall(&c, &cookie, "jira"));
    assert!(ended(&c, &cookie, &id).is_some());
    fs::remove_dir(default_dir(&c, "claude")).unwrap();
    let id = started(&uninstall(&c, &cookie, "jira"));
    assert_eq!(ended(&c, &cookie, &id), None);
    assert_eq!(changes(&fake), ["codex remove jira"]);
    assert!(in_store(&c).is_empty());
}

/// Installs `jira`, and once the job has looked into it and asks the agent, puts another commit
/// of the marketplace in place: `files` with this `marketplace.json`. How the job failed.
fn install_while_replaced(
    c: &TestCore,
    cookie: &str,
    fake: &FakePlugins,
    market: &str,
    json: &Value,
    files: &[(&str, &str)],
) -> Option<Value> {
    let asked = || fake.calls().iter().filter(|c| *c == "claude list").count();
    let before = asked();
    let held = fake.hold("claude", "list");
    // The request asks too, before there is a job.
    held.add_permits(1);
    let id = started(&install(c, cookie, market, "jira"));
    wait_until("the job to ask the agent", || asked() == before + 2);
    let folder = plugins_dir(c, "marketplaces").join(market);
    fs::remove_dir_all(folder.join("jira")).unwrap();
    write(
        &folder,
        ".claude-plugin/marketplace.json",
        &json.to_string(),
    );
    for (rel, text) in files {
        write(&folder, rel, text);
    }
    let replace = "UPDATE plugin_marketplaces SET commit_id = 'c0de' WHERE id = ?1";
    c.db().execute(replace, [market]).unwrap();
    held.add_permits(99);
    ended(c, cookie, &id).map(|failed| failed["error"].clone())
}

#[test]
fn installs_what_is_there_now() {
    let new = |json: Value, files: &[(&str, &str)], check: &dyn Fn(&TestCore, Option<Value>)| {
        let (c, cookie, fake, _) = core_with_agents(&["claude"]);
        let market = add_jira(&c, &cookie, "qa");
        fake.cannot_use("claude", "odd");
        let failed = install_while_replaced(&c, &cookie, &fake, &market, &json, files);
        if failed.is_some() {
            assert!(in_store(&c).is_empty());
            assert!(changes(&fake).is_empty());
        }
        check(&c, failed);
    };
    let same = || offering("qa", &["jira"]);

    let files = [("jira/skills/b/SKILL.md", SKILL), ("jira/x.md", "new")];
    new(same(), &files, &|c, failed| {
        assert_eq!(failed, None);
        let folder = store(c).join("plugins").join("jira");
        assert_eq!(names_in(&folder.join("skills")), ["b"]);
        assert_eq!(fs::read_to_string(folder.join("x.md")).unwrap(), "new");
        assert_eq!(commit_of(c, "jira"), "c0de");
    });

    let extras = [JIRA, ("jira/agents/x.md", "x")];
    let cant_install =
        json!({ "code": "CANT_INSTALL", "message": "This plugin can't be installed." });
    new(same(), &extras, &|_, failed| {
        assert_eq!(failed.as_ref(), Some(&cant_install));
    });
    new(offering("qa", &[]), &[], &|_, failed| {
        let gone = json!({ "code": "INTERNAL", "message": "jira is not in its marketplace." });
        assert_eq!(failed, Some(gone));
    });
    let servers = [JIRA, ("jira/.mcp.json", MCP)];
    new(same(), &servers, &|_, failed| {
        assert_eq!(failed.unwrap()["code"], "NO_AGENTS");
    });
}

#[test]
fn installs_what_is_in_another_repo_now() {
    let (c, cookie, fake, _) = core_with_agents(&["claude"]);
    let market = add_jira(&c, &cookie, "qa");
    let repo = Repo::new(&c, "far", &[("skills/far/SKILL.md", SKILL)]);
    let commit = common::plugins::sh(&repo.dir, &["rev-parse", "HEAD"]);
    let json = far(&[("jira", json!({ "source": "url", "url": repo.url() }))]);
    let failed = install_while_replaced(&c, &cookie, &fake, &market, &json, &[]);
    assert_eq!(failed, None);
    assert_eq!(commit_of(&c, "jira"), commit);
    let folder = store(&c).join("plugins").join("jira");
    assert_eq!(names_in(&folder.join("skills")), ["far"]);
    assert!(names_in(&plugins_dir(&c, "work")).is_empty());
}
