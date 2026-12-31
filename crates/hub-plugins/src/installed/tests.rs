use std::fs;

use serde_json::{Value, json};

use super::*;
use crate::alone::{Alone, OFFERED, url_of};
use crate::service::LIMIT;
use crate::testing::{SKILL, found, names_in, offering, row, states, write};

const JIRA: (&str, &str) = ("jira/skills/a/SKILL.md", SKILL);
const SKILLS: [(&str, &str); 1] = [("skills/a/SKILL.md", SKILL)];
const MCP: &str = r#"{"mcpServers":{"odd":{"command":"x"}}}"#;

#[tokio::test]
async fn installs_that_are_refused() {
    let alone = Alone::start_with(&["claude"], |_| {}).await;
    let mut names = vec!["good", "own", "Taken", "with-agents", "empty", "broken"];
    names.extend(["needs-settings", "needs-others", "server", "npm"]);
    let mut offered = offering("qa", &names);
    let plugins = offered["plugins"].as_array_mut().unwrap();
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
    let id = alone.add("qa", &offered, &files).await;
    alone.put_in_store(&id, "own", &SKILLS);
    alone.put_in_store("01ANOTHER", "taken", &SKILLS);
    alone.fake.put("claude", found("good", false, false));
    alone.fake.cannot_use("claude", "odd");

    for (market, name, why) in [
        ("01NOSUCH", "good", Refused::NotFound),
        (&id, "none", Refused::NotFound),
        (&id, "own", Refused::AlreadyInstalled),
        (&id, "OWN", Refused::AlreadyInstalled),
        (&id, "Taken", Refused::SameName),
        (&id, "with-agents", Refused::CantInstall),
        (&id, "needs-settings", Refused::CantInstall),
        (&id, "needs-others", Refused::CantInstall),
        (&id, "empty", Refused::CantInstall),
        (&id, "npm", Refused::CantInstall),
        (&id, "broken", Refused::CantInstall),
        (&id, "good", Refused::NoAgents),
        (&id, "server", Refused::NoAgents),
    ] {
        let refused = alone.plugins.install(market.into(), name.into()).await;
        assert_eq!(refused, Err(why), "{name}");
    }
    fs::remove_dir_all(alone.bin()).unwrap();
    let refused = alone.plugins.install(id, "good".into()).await;
    assert_eq!(refused, Err(Refused::NoAgents));
    assert!(alone.jobs().is_empty());
    assert!(alone.changes().is_empty());
    assert_eq!(alone.stored(), ["own", "taken"]);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn skips_the_agents_that_cannot() {
    let alone = Alone::start_with(&["agy", "claude", "codex"], |_| {}).await;
    let away = alone.home().join(".claude-away");
    alone.add_agent_at("d", "claude", Some(&away)).await;
    let files = [JIRA, ("jira/.mcp.json", MCP)];
    let id = alone.add("qa", &offering("qa", &["jira"]), &files).await;
    alone.fake.cannot_use("codex", "odd");
    alone.fake.put("agy", found("jira", false, true));

    assert_eq!(alone.take(&id, "jira").await, None);
    assert_eq!(alone.changes(), ["claude turn_on jira reinstall"]);
    assert_eq!(
        states(&alone.list().await, "jira"),
        ["unknown", "on", "cant_use", "unavailable"]
    );
    let theirs = alone.outside("agy").await["plugins"].clone();
    assert_eq!(theirs[0]["name"], "jira");
    assert_eq!(theirs[0]["enabled"], true);
    assert_eq!(alone.fake.plugins("agy"), [found("jira", false, true)]);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn one_agent_fails() {
    let alone = Alone::start_with(&["agy", "claude", "codex"], |_| {}).await;
    let id = alone.add_jira("qa").await;
    let why = "claude said no to me@example.com";
    alone.fake.fail("claude", "turn_on", why);
    let failed = alone.take(&id, "jira").await.unwrap();
    assert_eq!(failed["state"], "failed");
    assert_eq!(failed["step"], Value::Null);
    assert_eq!(
        failed["error"],
        json!({ "code": "AGENTS_FAILED", "message": "Couldn't change CLAUDE" })
    );
    assert_eq!(
        failed["failures"],
        json!([{ "agent": "claude", "message": "claude said no to [email]" }])
    );
    let listed = alone.list().await;
    assert_eq!(row(&listed, "jira")["installed"], true);
    assert_eq!(states(&listed, "jira"), ["on", "unknown", "on"]);
    assert_eq!(alone.fake.ours("claude", "jira"), None);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn an_agent_that_cannot_be_read_is_tried() {
    let alone = Alone::start_with(&["claude"], |_| {}).await;
    let id = alone.add_jira("qa").await;
    alone.fake.fail("claude", "list", "cannot read it");
    assert_eq!(alone.take(&id, "jira").await, None);
    assert_eq!(alone.changes(), ["claude turn_on jira reinstall"]);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn installs_again_after_the_store_lost_it() {
    let alone = Alone::start_with(&["claude"], |_| {}).await;
    let id = alone.add_jira("qa").await;
    assert_eq!(alone.take(&id, "jira").await, None);
    fs::remove_dir_all(alone.inner().store().join("plugins/jira")).unwrap();
    assert_eq!(row(&alone.list().await, "jira")["installed"], false);
    let theirs = alone.outside("claude").await["plugins"].clone();
    assert_eq!(theirs[0]["name"], "jira");
    assert_eq!(theirs[0]["kind"], "leftover");

    assert_eq!(alone.take(&id, "jira").await, None);
    assert_eq!(alone.changes(), ["claude turn_on jira reinstall"; 2]);
    let listed = alone.list().await;
    assert_eq!(row(&listed, "jira")["installed"], true);
    assert_eq!(states(&listed, "jira"), ["on"]);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn the_same_install_twice() {
    let alone = Alone::start_with(&["claude"], |_| {}).await;
    let id = alone.add_jira("qa").await;
    let install = || alone.plugins.install(id.clone(), "jira".into());
    let held = alone.fake.hold("claude", "turn_on");
    let job = install().await.unwrap();
    alone.held_at("claude", "turn_on").await;
    assert_eq!(install().await.as_ref(), Ok(&job));
    assert_eq!(alone.jobs().len(), 1);
    held.add_permits(9);
    assert_eq!(alone.end_of(&job).await, None);
    assert_eq!(alone.changes().len(), 1);
    assert_eq!(install().await, Err(Refused::AlreadyInstalled));
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn the_same_name_twice() {
    let alone = Alone::start_with(&["claude"], |_| {}).await;
    let files = [JIRA, ("other/skills/a/SKILL.md", SKILL)];
    let offered = offering("one", &["jira", "other"]);
    let one = alone.add("one", &offered, &files).await;
    let two = alone.add_jira("two").await;
    let install = |market: &str, name: &str| {
        let asked = alone.plugins.install(market.into(), name.into());
        alone.begin(asked)
    };
    let held = alone.fake.hold("claude", "turn_on");
    install(&one, "other").await;
    let first = install(&one, "jira").await;
    let second = install(&two, "jira").await;
    assert_ne!(first, second);
    assert_eq!(alone.job(&second).unwrap()["state"], "waiting");
    held.add_permits(9);
    let failed = alone.end_of(&second).await.unwrap();
    assert_eq!(
        failed["error"],
        json!({ "code": "SAME_NAME", "message": "Another plugin with this name is installed." })
    );
    assert_eq!(alone.job(&first), None);
    let listed = alone.list().await;
    let rows = listed["plugins"].as_array().unwrap();
    let is_installed = |market: &str| {
        let is_it = |row: &&Value| row["name"] == "jira" && row["marketplace"] == market;
        rows.iter().find(is_it).unwrap()["installed"] == true
    };
    assert!(is_installed(&one) && !is_installed(&two));
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn an_install_that_takes_too_long() {
    let alone = Alone::start_with(&["claude", "codex"], |_| {}).await;
    let id = alone.add_jira("qa").await;
    let held = alone.fake.hold("codex", "turn_on");
    let asked = alone.plugins.install(id, "jira".into());
    let job = alone.begin(asked).await;
    alone.held_at("codex", "turn_on").await;
    alone.time_passes(LIMIT).await;
    let failed = alone.end_of(&job).await.unwrap();
    assert_eq!(failed["error"]["code"], "TIMED_OUT");
    held.add_permits(9);
    let listed = alone.list().await;
    assert_eq!(row(&listed, "jira")["installed"], true);
    assert_eq!(states(&listed, "jira"), ["on", "unknown"]);
    assert_eq!(alone.fake.ours("codex", "jira"), None);

    assert_eq!(alone.switch("jira", "codex", true).await, None);
    assert_eq!(states(&alone.list().await, "jira"), ["on", "on"]);
    alone.plugins.shutdown().await;
}

fn far(plugins: &[(&str, Value)]) -> Value {
    let plugin = |(name, source): &(&str, Value)| json!({ "name": name, "source": source, "description": "Far" });
    let plugins: Vec<Value> = plugins.iter().map(plugin).collect();
    json!({ "name": "qa", "plugins": plugins })
}

fn skills(alone: &Alone, plugin: &str) -> Vec<String> {
    let folder = alone.inner().store().join("plugins").join(plugin);
    names_in(&folder.join("skills"))
}

#[tokio::test]
async fn installs_from_another_repo() {
    let alone = Alone::start_with(&["claude"], |_| {}).await;
    let url = url_of("far");
    let files = [
        ("skills/one/SKILL.md", SKILL),
        ("sub/dir/skills/deep/SKILL.md", SKILL),
    ];
    let first = alone.git.commit(&url, &files);
    alone.git.tag(&url, "v1");
    let last = alone.git.commit(&url, &[("skills/two/SKILL.md", SKILL)]);
    let offered = far(&[
        ("newest", json!({ "source": "url", "url": url })),
        (
            "tagged",
            json!({ "source": "url", "url": url, "ref": "v1" }),
        ),
        (
            "fixed",
            json!({ "source": "url", "url": url, "sha": first }),
        ),
        (
            "deep",
            json!({ "source": "git-subdir", "url": url, "path": "sub/dir" }),
        ),
    ]);
    let id = alone.add("qa", &offered, &[]).await;
    assert_eq!(row(&alone.list().await, "newest")["install"], "unchecked");

    let downloading = alone.git.hold(&url);
    let held = alone.fake.hold("claude", "turn_on");
    let asked = alone.plugins.install(id.clone(), "newest".into());
    let job = alone.begin(asked).await;
    let step = || alone.job(&job).map(|job| job["step"].clone());
    alone.downloading(&url).await;
    assert_eq!(step(), Some(json!("downloading")));
    downloading.add_permits(9);
    alone.held_at("claude", "turn_on").await;
    assert_eq!(step(), Some(json!("installing")));
    held.add_permits(9);
    assert_eq!(alone.end_of(&job).await, None);
    for name in ["tagged", "fixed", "deep"] {
        assert_eq!(alone.take(&id, name).await, None, "{name}");
    }

    let listed = alone.list().await;
    for (name, commit, has) in [
        ("newest", &last, vec!["one", "two"]),
        ("tagged", &first, vec!["one"]),
        ("fixed", &first, vec!["one"]),
        ("deep", &last, vec!["deep"]),
    ] {
        assert_eq!(alone.marker(name).commit, *commit, "{name}");
        assert_eq!(skills(&alone, name), has, "{name}");
        let row = row(&listed, name);
        assert_eq!(row["installed"], true, "{name}");
        assert_eq!(row["install"], "yes", "{name}");
        assert_eq!(row["skills"], has.len(), "{name}");
        assert_eq!(states(&listed, name), ["on"], "{name}");
    }
    assert!(alone.work().is_empty());
    alone.plugins.shutdown().await;
}

async fn with_far(files: &[(&str, &str)]) -> (Alone, String) {
    let alone = Alone::start_with(&["claude"], |_| {}).await;
    alone.git.commit(&url_of("far"), files);
    let source = json!({ "source": "url", "url": url_of("far") });
    let id = alone.add("qa", &far(&[("far", source)]), &[]).await;
    (alone, id)
}

#[tokio::test]
async fn what_was_found_is_kept() {
    let files = [
        ("skills/a/SKILL.md", SKILL),
        ("skills/b/SKILL.md", SKILL),
        ("agents/x.md", "x"),
    ];
    let (alone, id) = with_far(&files).await;
    let failed = alone.take(&id, "far").await.unwrap();
    assert_eq!(
        failed["error"],
        json!({ "code": "CANT_INSTALL", "message": "This plugin can't be installed." })
    );
    let now = row(&alone.list().await, "far");
    assert_eq!(now["install"], "extras");
    assert_eq!(now["extras"], json!(["agents"]));
    assert_eq!(now["skills"], 2);
    assert_eq!(now["mcpServers"], 0);
    assert_eq!(now["claudeOnlyText"], false);
    assert_eq!(now["description"], "Far");
    assert_eq!(now["installed"], false);

    let again = alone.plugins.install(id, "far".into()).await;
    assert_eq!(again, Err(Refused::CantInstall));
    assert_eq!(alone.git.downloads(&url_of("far")), 1);
    assert_eq!(alone.jobs(), [failed]);
    assert!(alone.changes().is_empty());
    assert!(alone.stored().is_empty());
    assert!(alone.work().is_empty());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn another_repo_that_cannot_be_read() {
    let mut alone = Alone::start_with(&["claude"], |_| {}).await;
    let files = [
        ("good/skills/a/SKILL.md", SKILL),
        ("broken/skills/a/SKILL.md", SKILL),
        ("broken/.claude-plugin/plugin.json", "{"),
    ];
    alone.git.commit(&url_of("far"), &files);
    let at = |repo: &str, path: &str| json!({ "source": "git-subdir", "url": url_of(repo), "path": path });
    let offered = far(&[
        ("good", at("far", "good")),
        ("gone", at("none", "good")),
        ("no-folder", at("far", "no/such")),
        ("broken", at("far", "broken")),
    ]);
    let id = alone.add("qa", &offered, &[]).await;
    async fn fails(alone: &Alone, id: &str, name: &str) -> Value {
        let failed = alone.take(id, name).await;
        let failed = failed.unwrap_or_else(|| panic!("{name} was installed"));
        let now = row(&alone.list().await, name);
        assert_eq!(now["install"], "unchecked", "{name}");
        assert!(alone.work().is_empty(), "{name}");
        failed["error"].clone()
    }
    let gone = fails(&alone, &id, "gone").await;
    assert_eq!(gone["code"], "DOWNLOAD_FAILED");
    assert_ne!(gone["message"], "");
    assert_eq!(
        fails(&alone, &id, "no-folder").await,
        json!({ "code": "INTERNAL", "message": "the plugin's folder does not exist" })
    );
    let broken = fails(&alone, &id, "broken").await;
    assert_eq!(broken["code"], "INTERNAL");
    let message = broken["message"].as_str().unwrap();
    assert!(
        message.contains("plugin.json is not valid JSON"),
        "{message}"
    );

    alone.knobs.git = None;
    alone.restart().await;
    assert_eq!(
        fails(&alone, &id, "good").await,
        json!({ "code": "DOWNLOAD_FAILED", "message": "git not found" })
    );
    let checks = "SELECT COUNT(*) FROM plugin_checks";
    let checks: i64 = alone.db(|c| c.query_row(checks, [], |r| r.get(0))).await;
    assert_eq!(checks, 0);
    assert!(alone.changes().is_empty());
    assert!(alone.stored().is_empty());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_download_that_takes_too_long_leaves_nothing() {
    let (alone, id) = with_far(&SKILLS).await;
    alone.git.hold(&url_of("far"));
    let job = alone.begin(alone.plugins.install(id, "far".into())).await;
    alone.downloading(&url_of("far")).await;
    assert_eq!(alone.work(), std::slice::from_ref(&job));
    alone.time_passes(LIMIT).await;
    let failed = alone.end_of(&job).await.unwrap();
    assert_eq!(failed["error"]["code"], "TIMED_OUT");
    assert!(alone.work().is_empty());
    assert!(alone.stored().is_empty());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_refresh_forgets_what_was_found() {
    let files = [("skills/a/SKILL.md", SKILL), ("agents/x.md", "x")];
    let (alone, id) = with_far(&files).await;
    let (qa, far) = (url_of("qa"), url_of("far"));
    let state = async || row(&alone.list().await, "far")["install"].clone();
    let cant_install = async || {
        let failed = alone.take(&id, "far").await.unwrap();
        assert_eq!(failed["error"]["code"], "CANT_INSTALL");
    };
    cant_install().await;
    assert_eq!(state().await, "extras");
    let commit = alone.git.commit(&qa, &[("README.md", "x")]);
    assert_eq!(alone.refresh(&id).await, None);
    assert_eq!(state().await, "unchecked");
    cant_install().await;

    alone.git.commit_without(&far, "agents", &[]);
    alone.git.fail(&qa, "gone");
    let failed = alone.refresh(&id).await.unwrap();
    assert_eq!(failed["error"]["code"], "DOWNLOAD_FAILED");
    assert_eq!(state().await, "extras");
    let refused = alone.plugins.install(id.clone(), "far".into()).await;
    assert_eq!(refused, Err(Refused::CantInstall));
    alone.git.mend(&qa);
    assert_eq!(alone.refresh(&id).await, None);
    let row_now = alone.db(|c| marketplaces::rows(c)).await.remove(0);
    assert_eq!(row_now.commit, commit);
    assert_eq!(state().await, "unchecked");
    assert_eq!(alone.take(&id, "far").await, None);
    let installed = row(&alone.list().await, "far");
    assert_eq!(installed["installed"], true);
    assert_eq!(installed["install"], "yes");

    assert_eq!(alone.refresh(&id).await, None);
    let has_checked = || alone.progress()["checks"] == json!([]);
    alone.until("the check to end", has_checked).await;
    let listed = alone.list().await;
    let now = row(&listed, "far");
    assert_eq!(now["install"], "yes");
    assert_eq!(now["update"], Value::Null);
    for field in ["installed", "version", "skills", "mcpServers", "agents"] {
        assert_eq!(now[field], installed[field], "{field}");
    }
    assert_eq!(states(&listed, "far"), ["on"]);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn no_agent_after_the_download() {
    let files = [("skills/a/SKILL.md", SKILL), (".mcp.json", MCP)];
    let (alone, id) = with_far(&files).await;
    alone.fake.cannot_use("claude", "odd");
    assert_eq!(states(&alone.list().await, "far"), ["unknown"]);
    let failed = alone.take(&id, "far").await.unwrap();
    assert_eq!(
        failed["error"],
        json!({ "code": "NO_AGENTS", "message": "No agent can take this plugin." })
    );
    assert_eq!(failed["failures"], json!([]));
    assert!(alone.stored().is_empty());
    assert!(alone.changes().is_empty());
    let listed = alone.list().await;
    assert_eq!(row(&listed, "far")["install"], "yes");
    assert_eq!(row(&listed, "far")["mcpServers"], 1);
    assert_eq!(states(&listed, "far"), ["cant_use"]);
    let again = alone.plugins.install(id, "far".into()).await;
    assert_eq!(again, Err(Refused::NoAgents));
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_restart_during_an_install() {
    let mut alone = Alone::start_with(&["agy", "claude", "codex"], |_| {}).await;
    let id = alone.add_jira("qa").await;
    let held = alone.fake.hold("claude", "turn_on");
    let asked = alone.plugins.install(id, "jira".into());
    alone.begin(asked).await;
    alone.held_at("claude", "turn_on").await;
    assert_eq!(alone.changes().len(), 2);
    alone.restart().await;
    held.add_permits(9);
    let has_all = || {
        let is_off = |kind: &&str| alone.fake.ours(kind, "jira") == Some(false);
        ["claude", "codex"].iter().all(is_off) && alone.jobs().is_empty()
    };
    alone.until("each to have it", has_all).await;
    let listed = alone.list().await;
    assert_eq!(row(&listed, "jira")["installed"], true);
    assert_eq!(states(&listed, "jira"), ["on", "off", "off"]);
    for agent in ["claude", "codex"] {
        assert_eq!(alone.switch("jira", agent, true).await, None);
    }
    assert_eq!(states(&alone.list().await, "jira"), ["on", "on", "on"]);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn switches_one_agent() {
    let alone = Alone::start_with(&["claude", "codex"], |_| {}).await;
    let fake = &alone.fake;
    let manifest = |version: &str| json!({ "name": "jira", "version": version }).to_string();
    let path = "jira/.claude-plugin/plugin.json";
    let files = [JIRA, (path, &*manifest("1.0.0"))];
    let id = alone.add("qa", &offering("qa", &["jira"]), &files).await;
    assert_eq!(alone.take(&id, "jira").await, None);
    alone
        .git
        .commit(&url_of("qa"), &[(path, &manifest("2.0.0"))]);
    assert_eq!(alone.refresh(&id).await, None);
    let index = alone.inner().store().join(OFFERED);
    let before = alone.changes().len();

    let held = fake.hold("codex", "turn_off");
    let off = alone
        .plugins
        .switch("JIRA".into(), "codex".into(), false)
        .await;
    alone.held_at("codex", "turn_off").await;
    let job = off.unwrap();
    assert_eq!(
        alone.jobs(),
        [json!({
            "id": job, "kind": "turn_off", "plugin": "jira", "marketplace": id,
            "agent": "codex", "project": null, "url": null, "state": "running",
            "step": "changing",
            "error": null, "failures": [],
        })]
    );
    held.add_permits(1);
    assert_eq!(alone.end_of(&job).await, None);
    assert_eq!(states(&alone.list().await, "jira"), ["on", "off"]);

    held.add_permits(1);
    assert_eq!(alone.switch("jira", "codex", false).await, None);
    fake.take("codex", "jira");
    fs::write(&index, "{").unwrap();
    let held = fake.hold("codex", "turn_on");
    let on = alone
        .plugins
        .switch("jira".into(), "codex".into(), true)
        .await;
    alone.held_at("codex", "turn_on").await;
    let index: Value = serde_json::from_slice(&fs::read(&index).unwrap()).unwrap();
    assert_eq!(index["plugins"][0]["name"], "jira");
    held.add_permits(1);
    assert_eq!(alone.end_of(&on.unwrap()).await, None);
    assert_eq!(states(&alone.list().await, "jira"), ["on", "on"]);
    assert_eq!(fake.plugins("codex")[0].version.as_deref(), Some("1.0.0"));
    assert_eq!(
        alone.changes()[before..],
        [
            "codex turn_off jira",
            "codex turn_off jira",
            "codex turn_on jira"
        ]
    );
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn switches_that_are_refused() {
    let alone = Alone::start_with(&["agy", "claude", "codex"], |_| {}).await;
    let fake = &alone.fake;
    let away = alone.home().join(".claude-away");
    alone.add_agent_at("d", "claude", Some(&away)).await;
    let files = [("skills/a/SKILL.md", SKILL), (".mcp.json", MCP)];
    alone.put_in_store("01GONE", "jira", &files);
    alone.put_in_store("01GONE", "both", &SKILLS);
    fake.cannot_use("claude", "odd");
    fake.put("codex", found("jira", false, true));
    fake.put("codex", found("both", false, true));
    fake.put("codex", found("both", true, true));

    let hint = alone.list().await["agents"][3]["reason"].clone();
    assert!(hint.is_string());
    for (plugin, agent) in [("none", "claude"), ("jira", "nobody")] {
        let refused = alone.plugins.switch(plugin.into(), agent.into(), true);
        assert_eq!(refused.await, Err(Refused::NotFound));
    }
    assert!(alone.jobs().is_empty());

    let theirs = fake.plugins("codex");
    let cant_use = json!("This agent can't use this plugin's MCP server.");
    let outside = json!("This plugin was installed outside the Hub.");
    for (agent, on, message) in [
        ("d", true, &hint),
        ("d", false, &hint),
        ("claude", true, &cant_use),
        ("codex", true, &outside),
        ("codex", false, &outside),
    ] {
        let failed = alone.switch("jira", agent, on).await.unwrap();
        assert_eq!(failed["error"]["code"], "AGENTS_FAILED");
        let expected = json!([{ "agent": agent, "message": message }]);
        assert_eq!(failed["failures"], expected);
    }
    assert_eq!(fake.plugins("codex"), theirs);
    assert_eq!(
        alone.changes(),
        ["codex turn_on jira", "codex turn_off jira"]
    );

    for (plugin, agent) in [("jira", "claude"), ("both", "codex")] {
        assert_eq!(alone.switch(plugin, agent, false).await, None);
    }
    assert_eq!(
        alone.changes()[2..],
        ["claude turn_off jira", "codex turn_off both"]
    );
    fake.fail("agy", "list", "cannot read it");
    assert_eq!(alone.switch("jira", "agy", true).await, None);
    assert_eq!(alone.changes()[4..], ["agy turn_on jira"]);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_switch_that_fails() {
    let alone = Alone::start_with(&["claude", "codex"], |_| {}).await;
    let fake = &alone.fake;
    let id = alone.add_jira("qa").await;
    assert_eq!(alone.take(&id, "jira").await, None);
    fake.fail("codex", "turn_off", "codex said no");
    let failed = alone.switch("jira", "codex", false).await.unwrap();
    assert_eq!(
        failed["error"],
        json!({ "code": "AGENTS_FAILED", "message": "Couldn't change CODEX" })
    );
    assert_eq!(
        failed["failures"],
        json!([{ "agent": "codex", "message": "codex said no" }])
    );
    assert_eq!(failed["agent"], "codex");
    assert_eq!(states(&alone.list().await, "jira"), ["on", "on"]);
    assert_eq!(alone.switch("jira", "claude", false).await, None);
    assert_eq!(alone.jobs(), [failed]);
    fake.mend("codex", "turn_off");
    let held = fake.hold("codex", "turn_off");
    let asked = alone.plugins.switch("jira".into(), "codex".into(), false);
    let again = alone.begin(asked).await;
    let shown = alone.jobs();
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert_eq!(shown[0]["id"], again.as_str());
    held.add_permits(1);
    assert_eq!(alone.end_of(&again).await, None);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_switch_makes_only_its_agents_failure_old() {
    let alone = Alone::start_with(&["claude", "codex"], |_| {}).await;
    let id = alone.add_jira("qa").await;
    for kind in ["claude", "codex"] {
        alone.fake.fail_times(kind, "turn_on", "it said no", 1);
    }
    let failed = alone.take(&id, "jira").await.unwrap();
    let message = &failed["error"]["message"];
    assert_eq!(*message, "Couldn't change CLAUDE, CODEX");
    assert_eq!(alone.switch("jira", "claude", true).await, None);
    let left = alone.job(failed["id"].as_str().unwrap()).unwrap();
    assert_eq!(left["error"]["message"], "Couldn't change CODEX");
    let why = json!([{ "agent": "codex", "message": "it said no" }]);
    assert_eq!(left["failures"], why);
    assert_eq!(alone.switch("jira", "codex", true).await, None);
    assert!(alone.jobs().is_empty());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn the_last_press_wins() {
    let alone = Alone::start_with(&["claude"], |_| {}).await;
    alone.put_in_store("01GONE", "jira", &SKILLS);
    let held = alone.fake.hold("claude", "turn_on");
    let press = |on: bool| {
        let asked = alone.plugins.switch("jira".into(), "claude".into(), on);
        alone.begin(asked)
    };
    let on = press(true).await;
    assert_eq!(press(true).await, on);
    let off = press(false).await;
    let on_again = press(true).await;
    assert_eq!(press(true).await, on_again);
    let shown: Vec<Value> = alone.jobs().iter().map(|job| job["id"].clone()).collect();
    assert_eq!(shown, [on.as_str(), off.as_str(), on_again.as_str()]);
    held.add_permits(9);
    assert_eq!(alone.end_of(&on_again).await, None);
    assert!(alone.jobs().is_empty());
    assert_eq!(
        alone.changes(),
        [
            "claude turn_on jira",
            "claude turn_off jira",
            "claude turn_on jira"
        ]
    );
    assert_eq!(states(&alone.list().await, "jira"), ["on"]);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_press_asks_no_agent() {
    let alone = Alone::start_with(&["claude"], |_| {}).await;
    alone.put_in_store("01GONE", "jira", &SKILLS);
    alone.fake.hold("claude", "list");
    let held = alone.fake.hold("claude", "turn_on");
    let press = |on: bool| alone.plugins.switch("jira".into(), "claude".into(), on);
    press(true).await.unwrap();
    let last = press(false).await.unwrap();
    held.add_permits(1);
    assert_eq!(alone.end_of(&last).await, None);
    assert_eq!(
        alone.fake.calls(),
        ["claude turn_on jira", "claude turn_off jira"]
    );
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_failure_outlives_what_waited_for_another_agent() {
    let alone = Alone::start_with(&["claude", "codex"], |_| {}).await;
    alone.put_in_store("01GONE", "jira", &SKILLS);
    alone.fake.fail("claude", "turn_on", "claude said no");
    let held = alone.fake.hold("claude", "turn_on");
    let press = |agent: &str, on: bool| {
        let asked = alone.plugins.switch("jira".into(), agent.into(), on);
        alone.begin(asked)
    };
    let failing = press("claude", true).await;
    let other = press("codex", true).await;
    held.add_permits(1);
    let failed = alone.end_of(&failing).await.unwrap();
    assert_eq!(failed["failures"][0]["message"], "claude said no");
    assert_eq!(alone.end_of(&other).await, None);
    assert_eq!(alone.jobs(), [failed]);

    press("claude", true).await;
    let off = press("claude", false).await;
    held.add_permits(1);
    assert_eq!(alone.end_of(&off).await, None);
    assert!(alone.jobs().is_empty());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_plugin_gone_from_its_marketplace() {
    let alone = Alone::start_with(&["claude"], |_| {}).await;
    let id = alone.add_jira("qa").await;
    assert_eq!(alone.take(&id, "jira").await, None);
    alone.publish("qa", &offering("qa", &[]));
    assert_eq!(alone.refresh(&id).await, None);

    for (on, state) in [(false, "off"), (true, "on")] {
        assert_eq!(alone.switch("jira", "claude", on).await, None);
        let listed = alone.list().await;
        assert_eq!(row(&listed, "jira")["installed"], true);
        assert_eq!(states(&listed, "jira"), [state]);
    }
    assert_eq!(alone.uninstall("jira").await, None);
    assert_eq!(alone.list().await["plugins"], json!([]));
    alone.plugins.shutdown().await;
}

async fn install_while_replaced(
    alone: &Alone,
    offered: &Value,
    files: &[(&str, &str)],
) -> Option<Value> {
    let id = alone.add_jira("qa").await;
    let asked = || {
        let calls = alone.fake.calls();
        calls.iter().filter(|call| *call == "claude list").count()
    };
    let held = alone.fake.hold("claude", "list");
    held.add_permits(1);
    let begun = alone.begin(alone.plugins.install(id.clone(), "jira".into()));
    let job = begun.await;
    let asks = || asked() == 2;
    alone.until("the job to ask the agent", asks).await;
    let folder = alone.inner().marketplaces().join(&id);
    fs::remove_dir_all(folder.join("jira")).unwrap();
    write(&folder, OFFERED, &offered.to_string());
    for (rel, text) in files {
        write(&folder, rel, text);
    }
    let replace = "UPDATE plugin_marketplaces SET commit_id = 'c0de'";
    alone.db(|c| c.execute(replace, [])).await;
    held.add_permits(99);
    let failed = alone.end_of(&job).await;
    failed.map(|failed| failed["error"].clone())
}

#[tokio::test]
async fn installs_what_is_there_now() {
    let same = offering("qa", &["jira"]);
    let new = async |offered: &Value, files: &[(&str, &str)]| {
        let alone = Alone::start_with(&["claude"], |_| {}).await;
        alone.fake.cannot_use("claude", "odd");
        let failed = install_while_replaced(&alone, offered, files).await;
        if failed.is_some() {
            assert!(alone.stored().is_empty());
            assert!(alone.changes().is_empty());
        }
        alone.plugins.shutdown().await;
        (alone, failed)
    };

    let files = [("jira/skills/b/SKILL.md", SKILL), ("jira/x.md", "new")];
    let (alone, failed) = new(&same, &files).await;
    assert_eq!(failed, None);
    assert_eq!(skills(&alone, "jira"), ["b"]);
    let text = alone.inner().store().join("plugins/jira/x.md");
    assert_eq!(fs::read_to_string(text).unwrap(), "new");
    assert_eq!(alone.marker("jira").commit, "c0de");

    let (_, failed) = new(&same, &[JIRA, ("jira/agents/x.md", "x")]).await;
    let cant_install =
        json!({ "code": "CANT_INSTALL", "message": "This plugin can't be installed." });
    assert_eq!(failed, Some(cant_install));
    let (_, failed) = new(&offering("qa", &[]), &[]).await;
    let gone = json!({ "code": "INTERNAL", "message": "jira is not in its marketplace." });
    assert_eq!(failed, Some(gone));
    let (_, failed) = new(&same, &[JIRA, ("jira/.mcp.json", MCP)]).await;
    assert_eq!(failed.unwrap()["code"], "NO_AGENTS");
}

#[tokio::test]
async fn installs_what_is_in_another_repo_now() {
    let alone = Alone::start_with(&["claude"], |_| {}).await;
    let files = [("skills/far/SKILL.md", SKILL)];
    let commit = alone.git.commit(&url_of("far"), &files);
    let offered = far(&[("jira", json!({ "source": "url", "url": url_of("far") }))]);
    let failed = install_while_replaced(&alone, &offered, &[]).await;
    assert_eq!(failed, None);
    assert_eq!(alone.marker("jira").commit, commit);
    assert_eq!(skills(&alone, "jira"), ["far"]);
    assert!(alone.work().is_empty());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn installing_starts_without_settings() {
    let alone = Alone::start_with(&["claude"], |_| {}).await;
    let files = [JIRA, ("jenkins/skills/a/SKILL.md", SKILL)];
    let offered = offering("qa", &["jira", "jenkins"]);
    let id = alone.add("qa", &offered, &files).await;
    for (project, plugin, on) in [
        ("one", "Jira", false),
        ("two", "jira", true),
        ("two", "jenkins", true),
    ] {
        alone.switch_in_project("claude", project, plugin, on).await;
    }
    assert_eq!(alone.take(&id, "jira").await, None);
    let left = ["claude two jenkins 1"];
    assert_eq!(alone.switched_in_projects().await, left);

    let away = "ALTER TABLE project_switches RENAME TO away";
    alone.db(|c| c.execute(away, [])).await;
    let failed = alone.take(&id, "jenkins").await.unwrap();
    assert_eq!(failed["error"]["code"], "INTERNAL");
    assert_eq!(alone.stored(), ["jira"]);
    alone.plugins.shutdown().await;
}
