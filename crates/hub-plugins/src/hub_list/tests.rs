use std::fs;

use hub_agent_base::{Status, registry};
use serde_json::json;

use super::*;
use crate::alone::{Alone, url_of};
use crate::testing::{MCP, SKILL, failures, found, offering, row, states};

#[tokio::test]
async fn the_state_in_each_agent() {
    let alone = Alone::start_with(&["claude", "codex"], |_| {}).await;
    let fake = &alone.fake;
    let names = [
        "on", "off", "both", "out-on", "out-off", "left", "mcp", "mcp-on", "mcp-off", "plain",
    ];
    let offered: Vec<Value> = names
        .iter()
        .flat_map(|name| [name.to_string(), format!("in-{name}")])
        .map(|name| json!({ "name": name, "source": "./all" }))
        .chain([json!({ "name": "far", "source": { "source": "github", "repo": "o/far" } })])
        .collect();
    let offered = json!({ "name": "qa", "plugins": offered });
    let files = [("all/skills/a/SKILL.md", SKILL), ("all/.mcp.json", MCP)];
    let id = alone.add("qa", &offered, &files).await;
    for name in names {
        let mut files = vec![("skills/a/SKILL.md", SKILL)];
        if name.starts_with("mcp") {
            files.push((".mcp.json", MCP));
        }
        alone.put_in_store(&id, &format!("in-{name}"), &files);
    }
    for (name, ours, enabled) in [
        ("on", true, true),
        ("in-on", true, true),
        ("in-off", true, false),
        ("in-mcp-on", true, true),
        ("in-mcp-off", true, false),
        ("in-both", false, true),
        ("in-both", true, false),
        ("both", false, false),
        ("both", true, true),
        ("out-on", false, true),
        ("in-out-on", false, true),
        ("out-off", false, false),
        ("in-out-off", false, false),
        ("left", true, true),
    ] {
        fake.put("claude", found(name, ours, enabled));
    }

    let theirs = async |agent: &str| {
        let answer = alone.outside(agent).await;
        assert_eq!(answer["error"], Value::Null);
        let text = |row: &Value| {
            let on = if row["enabled"] == true { "on" } else { "off" };
            let [name, kind] = ["name", "kind"].map(|key| row[key].as_str().unwrap());
            format!("{name} {kind} {on}")
        };
        let rows = answer["plugins"].as_array().unwrap().iter();
        rows.map(text).collect::<Vec<_>>()
    };
    let own = [
        "both leftover on",
        "both own off",
        "in-both own on",
        "in-out-off own off",
        "in-out-on own on",
        "left leftover on",
        "on leftover on",
        "out-off own off",
        "out-on own on",
    ];
    assert_eq!(theirs("claude").await, own);
    assert_eq!(theirs("codex").await, [""; 0]);
    let has_all = || alone.jobs().is_empty() && fake.ours("codex", "in-plain") == Some(false);
    alone.until("each to have what it lacks", has_all).await;

    let first = |list: &Value, name: &str| states(list, name)[0].clone();
    let other = |name: &str| match name.starts_with("in-") {
        true => "off",
        false => "unknown",
    };
    let listed = alone.list().await;
    for (name, state) in [
        ("in-on", "on"),
        ("in-off", "off"),
        ("in-both", "off"),
        ("in-out-on", "unknown"),
        ("in-out-off", "unknown"),
        ("in-plain", "off"),
        ("in-mcp", "off"),
        ("in-mcp-on", "on"),
        ("in-mcp-off", "off"),
        ("on", "unknown"),
        ("left", "unknown"),
        ("both", "unknown"),
        ("out-on", "unknown"),
        ("out-off", "unknown"),
        ("plain", "unknown"),
        ("mcp", "unknown"),
        ("far", "unknown"),
    ] {
        assert_eq!(first(&listed, name), state, "{name}");
        assert_eq!(states(&listed, name)[1], other(name), "{name}");
    }
    assert_eq!(theirs("claude").await, own);
    for (name, on) in [("in-on", true), ("in-off", false), ("in-both", false)] {
        assert_eq!(fake.ours("claude", name), Some(on), "{name}");
    }

    fake.cannot_use("claude", "odd");
    let result = json!({ "extras": [], "version": null, "skills": 1, "mcp": { "odd": {} },
                         "claudeOnlyText": false });
    alone
        .db(move |c| {
            let sql = "INSERT INTO plugin_checks (marketplace_id, plugin, commit_id, result)
                       SELECT id, 'far', commit_id, ?1 FROM plugin_marketplaces";
            c.execute(sql, [result.to_string()])
        })
        .await;
    let listed = alone.list().await;
    for (name, state) in [
        ("in-mcp", "cant_use"),
        ("in-mcp-on", "cant_use"),
        ("in-mcp-off", "cant_use"),
        ("mcp", "cant_use"),
        ("far", "cant_use"),
        ("in-plain", "off"),
        ("in-on", "on"),
        ("out-on", "cant_use"),
        ("left", "cant_use"),
    ] {
        assert_eq!(first(&listed, name), state, "{name}");
        assert_eq!(states(&listed, name)[1], other(name), "{name}");
    }

    fake.fail("claude", "list", "cannot read it");
    let answer = alone.outside("claude").await;
    assert_eq!(answer, json!({ "error": "cannot read it", "plugins": [] }));
    let listed = alone.list().await;
    assert_eq!(first(&listed, "in-on"), "on");
    assert_eq!(first(&listed, "out-on"), "cant_use");
    fs::remove_dir_all(alone.bin()).unwrap();
    let listed = alone.list().await;
    for name in ["in-on", "out-on"] {
        assert_eq!(states(&listed, name), ["unavailable", "unavailable"]);
    }
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn one_agent_does_not_stop_the_others() {
    let kinds = ["agy", "claude", "codex"];
    let alone = Alone::start_with(&kinds, |_| {}).await;
    let fake = &alone.fake;
    let id = alone.add_jira("qa").await;
    alone.put_in_store(&id, "jira", &[("skills/a/SKILL.md", SKILL)]);
    for kind in kinds {
        fake.put(kind, found("jira", true, true));
    }

    let held = kinds.map(|kind| fake.hold(kind, "list"));
    let let_go = async {
        let asked = || fake.calls().len() == 3;
        alone.until("every agent to be asked", asked).await;
        held.iter().for_each(|permits| permits.add_permits(1));
    };
    let [agy, claude, codex] = kinds.map(|kind| alone.outside(kind));
    let (agy, claude, codex, ()) = tokio::join!(agy, claude, codex, let_go);
    for answer in [agy, claude, codex] {
        assert_eq!(answer, json!({ "error": null, "plugins": [] }));
    }
    let listed = alone.list().await;
    assert_eq!(states(&listed, "jira"), ["on", "on", "on"]);
    held.iter().for_each(|permits| permits.add_permits(100));

    let shown = async || {
        let settings = &alone.inner().settings;
        let records = alone.db(|c| Ok(registry::records(c))).await.unwrap();
        let env = settings.agent_env.as_ref().unwrap();
        registry::show(records, env, &settings.kinds)
    };
    assert_eq!(shown().await[1].status, Status::NotSignedIn);
    fake.fail("codex", "list", "codex said no to me@example.com");
    let folder = alone.home().join(".claude-work");
    alone.add_agent_at("d", "claude", Some(&folder)).await;
    alone.add_agent_at("e", "newer", None).await;
    for cli in fs::read_dir(alone.bin()).unwrap() {
        let cli = cli.unwrap();
        if cli.file_name().to_string_lossy().starts_with("agy") {
            fs::remove_file(cli.path()).unwrap();
        }
    }

    let listed = alone.list().await;
    let hints: Vec<Value> = shown()
        .await
        .iter()
        .map(|agent| json!(agent.hint))
        .collect();
    let expected = [
        ("AGY", false, &hints[0]),
        ("CLAUDE", true, &Value::Null),
        ("CODEX", true, &Value::Null),
        ("D", false, &hints[3]),
        ("E", false, &hints[4]),
    ];
    let agents = listed["agents"].as_array().unwrap();
    assert_eq!(agents.len(), expected.len());
    for (agent, (name, available, reason)) in agents.iter().zip(expected) {
        assert_eq!(agent["name"], name);
        assert_eq!(agent["available"], available, "{agent}");
        assert_eq!(agent["reason"], *reason, "{agent}");
        assert_eq!(agent["reason"].is_null(), available, "{agent}");
    }
    assert_eq!(
        states(&listed, "jira"),
        ["unavailable", "on", "on", "unavailable", "unavailable"]
    );
    let answers = [
        ("claude", &Value::Null),
        ("codex", &json!("codex said no to [email]")),
        ("agy", &hints[0]),
    ];
    for (agent, error) in answers {
        assert_eq!(alone.outside(agent).await["error"], *error);
    }
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn an_installed_plugin_stays_listed() {
    let alone = Alone::start_with(&[], |_| {}).await;
    let manifest = |version: &str| json!({ "name": "jira", "version": version }).to_string();
    let first = manifest("1.0.0");
    let files = [
        ("jira/.claude-plugin/plugin.json", &*first),
        ("jira/skills/a/SKILL.md", SKILL),
        ("other/skills/a/SKILL.md", SKILL),
    ];
    let offered = offering("qa", &["jira", "other"]);
    let id = alone.add("qa", &offered, &files).await;
    let files = [
        (".claude-plugin/plugin.json", &*first),
        ("skills/a/SKILL.md", SKILL),
    ];
    alone.put_in_store(&id, "jira", &files);
    let listed = alone.list().await;
    assert_eq!(row(&listed, "jira")["installed"], true);
    assert_eq!(row(&listed, "jira")["install"], "yes");
    assert_eq!(row(&listed, "other")["installed"], false);

    let files = [
        ("jira/.claude-plugin/plugin.json", &*manifest("2.0.0")),
        ("jira/skills/b/SKILL.md", "Say $ARGUMENTS"),
        ("jira/agents/x.md", "x"),
    ];
    alone.git.commit(&url_of("qa"), &files);
    assert_eq!(alone.refresh(&id).await, None);
    let now = row(&alone.list().await, "jira");
    assert_eq!(now["install"], "extras");
    assert_eq!(now["extras"], json!(["agents"]));
    let as_installed = |row: &Value| {
        assert_eq!(row["marketplace"], id.as_str());
        assert_eq!(row["installed"], true);
        assert_eq!(row["version"], "1.0.0");
        assert_eq!(row["skills"], 1);
        assert_eq!(row["mcpServers"], 0);
        assert_eq!(row["claudeOnlyText"], false);
    };
    as_installed(&now);

    alone.publish("qa", &offering("qa", &["other"]));
    assert_eq!(alone.refresh(&id).await, None);
    let listed = alone.list().await;
    as_installed(&row(&listed, "jira"));
    assert_eq!(listed["plugins"][0]["name"], "other");
    assert_eq!(listed["plugins"][1]["name"], "jira");
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_marketplace_that_cannot_be_read() {
    let alone = Alone::start_with(&[], |_| {}).await;
    let one = alone.add_jira("one").await;
    let files = [("jenkins/skills/a/SKILL.md", SKILL)];
    alone
        .add("two", &offering("two", &["jenkins"]), &files)
        .await;
    fs::remove_dir_all(alone.inner().marketplaces().join(&one)).unwrap();
    let listed = alone.list().await;
    assert_eq!(listed["marketplaces"][0]["id"], one.as_str());
    assert_eq!(
        listed["marketplaces"][0]["error"],
        "There is no .claude-plugin/marketplace.json."
    );
    assert_eq!(listed["marketplaces"][1]["error"], Value::Null);
    assert_eq!(listed["plugins"].as_array().unwrap().len(), 1);
    assert_eq!(row(&listed, "jenkins")["install"], "yes");

    assert_eq!(alone.refresh(&one).await, None);
    let listed = alone.list().await;
    assert_eq!(listed["marketplaces"][0]["error"], Value::Null);
    assert_eq!(row(&listed, "jira")["install"], "yes");
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn reading_jobs_asks_no_agent() {
    let alone = Alone::start_with(&["claude"], |_| {}).await;
    for _ in 0..20 {
        assert!(alone.jobs().is_empty());
    }
    alone.list().await;
    assert!(alone.fake.calls().is_empty());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn says_what_is_left() {
    let mut alone = Alone::with_installed(["claude", "codex", "agy"]).await;
    let none = [Value::Null, Value::Null, Value::Null];
    assert_eq!(alone.shown_as_left().await, none);
    alone.offer_version(2, &[]).await;
    alone
        .fake
        .fail_times("codex", "install_copy", "codex said no", 2);
    failures(alone.update().await);
    let left = json!({ "error": "codex said no" });
    let left = [Value::Null, left, Value::Null];
    assert_eq!(alone.shown_as_left().await, left);
    assert_eq!(alone.copy("codex"), Some((false, true)));

    let held = alone.fake.hold("codex", "install_copy");
    let id = alone.begin_settling("b").await;
    assert_eq!(alone.shown_as_left().await, none);
    held.add_permits(9);
    assert_eq!(alone.end_of(&id).await, None);
    assert_eq!(alone.shown_as_left().await, none);
    assert_eq!(alone.copy("codex"), Some((true, true)));

    alone.leave_of("JIRA", "c", true, None, true).await;
    let untried = json!({ "error": null });
    assert_eq!(alone.shown_as_left().await[2], untried);
    let held = alone.fake.hold("agy", "set_on");
    alone.restart().await;
    assert_eq!(alone.shown_as_left().await, none);
    held.add_permits(9);
    alone.settled().await;
    assert!(alone.jobs().is_empty());
    assert_eq!(alone.shown_as_left().await, none);
const KINDS: [&str; 3] = ["claude", "codex", "agy"];

async fn undone(alone: &Alone, plugin: &str) -> Vec<String> {
    let row = row(&alone.list().await, plugin);
    let text = |agent: &Value| {
        let state = agent["state"].as_str().unwrap();
        match &agent["pending"] {
            Value::Null => state.to_string(),
            pending => format!("{state}: {}", pending["error"]),
        }
    };
    row["agents"].as_array().unwrap().iter().map(text).collect()
}

#[tokio::test]
async fn the_hubs_own_list_waits_for_no_agent() {
    let (mut alone, id) = Alone::with_two_offered(&KINDS, |_| {}).await;
    assert_eq!(alone.take(&id, "jira").await, None);
    assert_eq!(alone.switch("jira", "codex", false).await, None);
    let held = KINDS.map(|kind| alone.fake.hold(kind, "list"));
    alone.restart().await;
    for kind in KINDS {
        alone.held_at(kind, "list").await;
    }
    let calls = alone.fake.calls();
    let listed = alone.list().await;
    assert_eq!(states(&listed, "jira"), ["on", "on", "off"]);
    assert_eq!(listed["marketplaces"][0]["name"], "qa");
    assert_eq!(row(&listed, "jira")["installed"], true);
    assert_eq!(row(&listed, "wiki")["install"], "yes");
    assert_eq!(alone.fake.calls(), calls);
    held.iter().for_each(|permits| permits.add_permits(99));
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn the_state_by_the_setting() {
    let (alone, id) = Alone::with_two_offered(&KINDS, |_| {}).await;
    assert_eq!(alone.take(&id, "jira").await, None);
    alone.put_setting("agy", "JIRA", false).await;
    assert_eq!(undone(&alone, "jira").await, ["off", "on", "on"]);
    assert_eq!(undone(&alone, "wiki").await, ["unknown"; 3]);

    alone.leave("codex", "jira", false, None).await;
    assert_eq!(undone(&alone, "jira").await, ["off", "on", "off: \"no\""]);
    let untried = "UPDATE plugin_pending SET error = NULL";
    alone.db(|c| c.execute(untried, [])).await;
    assert_eq!(undone(&alone, "jira").await, ["off", "on", "off: null"]);
    let held = alone.fake.hold("codex", "set_on");
    let asked = alone.plugins.settle("jira".into(), "codex".into());
    let job = alone.begin(asked).await;
    alone.held_at("codex", "set_on").await;
    assert_eq!(undone(&alone, "jira").await, ["off", "on", "off"]);
    held.add_permits(9);
    assert_eq!(alone.end_of(&job).await, None);
    assert_eq!(undone(&alone, "jira").await, ["off", "on", "off"]);

    let files = [("skills/a/SKILL.md", SKILL), (".mcp.json", MCP)];
    alone.put_in_store(&id, "odd", &files);
    alone.fake.cannot_use("claude", "odd");
    alone.put_setting("claude", "odd", true).await;
    alone.put_setting("agy", "odd", true).await;
    assert_eq!(undone(&alone, "odd").await, ["on", "cant_use", "unknown"]);
    alone.git.commit(&url_of("qa"), &[("wiki/.mcp.json", MCP)]);
    assert_eq!(alone.refresh(&id).await, None);
    let of_wiki = ["unknown", "cant_use", "unknown"];
    assert_eq!(undone(&alone, "wiki").await, of_wiki);

    alone.remove_cli("claude");
    for plugin in ["jira", "odd", "wiki"] {
        assert_eq!(undone(&alone, plugin).await[1], "unavailable");
    }
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn the_list_says_what_is_being_removed() {
    let (alone, id) = Alone::with_two_offered(&KINDS, |_| {}).await;
    let removing = async |plugin: &str| row(&alone.list().await, plugin)["removing"].clone();
    assert_eq!(alone.take(&id, "jira").await, None);
    assert_eq!(removing("jira").await, Value::Null);
    alone.fake.fail("codex", "remove", "codex said no");
    assert!(alone.uninstall("jira").await.is_some());
    let why = json!({ "error": "CODEX: codex said no" });
    assert_eq!(removing("jira").await, why);
    assert_eq!(removing("wiki").await, Value::Null);
    assert_eq!(undone(&alone, "jira").await, ["on"; 3]);

    alone.fake.fail("agy", "remove", "nor me@example.com");
    let held = alone.fake.hold("codex", "remove");
    let again = alone.begin(alone.plugins.uninstall("jira".into())).await;
    alone.held_at("codex", "remove").await;
    assert_eq!(removing("jira").await, json!({ "error": null }));
    let old = "UPDATE plugin_removals SET error = 'old'";
    alone.db(|c| c.execute(old, [])).await;
    assert_eq!(removing("jira").await, json!({ "error": null }));
    held.add_permits(9);
    assert!(alone.end_of(&again).await.is_some());
    assert_eq!(removing("jira").await, why);
    let untried = "UPDATE plugin_removals SET error = NULL";
    alone.db(|c| c.execute(untried, [])).await;
    assert_eq!(removing("jira").await, json!({ "error": null }));
    alone.plugins.shutdown().await;
}

const MANIFEST: &str = ".claude-plugin/plugin.json";

fn manifest(version: &str) -> String {
    json!({ "version": version }).to_string()
}

fn at(name: &str, rel: &str) -> String {
    format!("{name}/{rel}")
}

fn newer(version: Value) -> Value {
    json!({ "version": version, "blocked": null, "extras": [], "addsMcpServers": 0 })
}

async fn with_installed(names: &[&str], more: &[(&str, &str)]) -> (Alone, String) {
    let alone = Alone::start_with(&["claude"], |_| {}).await;
    let files: Vec<String> = names
        .iter()
        .map(|name| at(name, "skills/a/SKILL.md"))
        .collect();
    let files = files.iter().map(|path| (&**path, SKILL));
    let files: Vec<(&str, &str)> = files.chain(more.iter().copied()).collect();
    let id = alone.add("qa", &offering("qa", names), &files).await;
    for name in names {
        assert_eq!(alone.take(&id, name).await, None, "{name}");
    }
    (alone, id)
}

#[tokio::test]
async fn says_there_is_a_newer_one() {
    let names = ["raised", "same", "none"];
    let [raised, same] = ["raised", "same"].map(|name| at(name, MANIFEST));
    let versions = ["1.12.1", "2.0.0", "1.13.0"].map(manifest);
    let more = [(&*raised, &*versions[0]), (&*same, &*versions[1])];
    let (alone, id) = with_installed(&names, &more).await;
    let listed = alone.list().await;
    for name in names {
        assert_eq!(row(&listed, name)["update"], Value::Null, "{name}");
    }
    let files = [
        (&*raised, &*versions[2]),
        ("same/skills/a/SKILL.md", "Another way"),
        ("none/skills/a/SKILL.md", "Another way"),
    ];
    alone.git.commit(&url_of("qa"), &files);
    assert_eq!(alone.refresh(&id).await, None);
    let listed = alone.list().await;
    for (name, version) in [
        ("raised", json!("1.13.0")),
        ("same", json!("2.0.0")),
        ("none", Value::Null),
    ] {
        let row = row(&listed, name);
        assert_eq!(row["update"], newer(version), "{name}");
        assert_eq!(row["updateError"], Value::Null);
    }
    assert_eq!(row(&listed, "raised")["version"], "1.12.1");
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn says_nothing_without_a_newer_one() {
    let alone = Alone::start_with(&["claude"], |_| {}).await;
    let names = ["kept", "bare", "away", "taken", "gone"];
    let first = manifest("1.0.0");
    let files = names.map(|name| at(name, "skills/a/SKILL.md"));
    let mut files: Vec<(&str, &str)> = files.iter().map(|path| (&**path, SKILL)).collect();
    files.push(("kept/.claude-plugin/plugin.json", &first));
    let id = alone.add("qa", &offering("qa", &names), &files).await;
    for name in ["kept", "bare", "gone"] {
        assert_eq!(alone.take(&id, name).await, None, "{name}");
    }
    alone.put_in_store("01ANOTHER", "taken", &[("skills/a/SKILL.md", "x")]);
    let changed = [
        ("away/skills/a/SKILL.md", "Another way"),
        ("taken/skills/a/SKILL.md", "Another way"),
        ("README.md", "x"),
    ];
    alone.git.commit(&url_of("qa"), &changed);
    alone.publish("qa", &offering("qa", &names[..4]));
    assert_eq!(alone.refresh(&id).await, None);
    let listed = alone.list().await;
    let plugins = listed["plugins"].as_array().unwrap();
    assert!(plugins.len() >= names.len());
    for plugin in plugins {
        assert_eq!(plugin["update"], Value::Null, "{plugin}");
    }
    assert_eq!(row(&listed, "gone")["installed"], true);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_newer_one_that_cannot_be_installed() {
    let names = ["hooked", "asks", "emptied", "npm", "broken", "clash"];
    let (alone, id) = with_installed(&names, &[]).await;
    let before = alone.list().await;

    let mut offered = offering("qa", &names);
    offered["plugins"][1]["userConfig"] = json!({ "token": {} });
    offered["plugins"][3]["source"] = json!({ "source": "npm", "package": "x" });
    offered["plugins"][5]["skills"] = json!("./more");
    let version = manifest("3.0.0");
    let files = [
        ("hooked/hooks/hooks.json", "{}"),
        ("emptied/README.md", "x"),
        ("broken/.claude-plugin/plugin.json", "{"),
        ("clash/more/a/SKILL.md", SKILL),
        ("clash/.claude-plugin/plugin.json", &version),
    ];
    let gone = "emptied/skills";
    alone.git.commit_without(&url_of("qa"), gone, &files);
    alone.publish("qa", &offered);
    assert_eq!(alone.refresh(&id).await, None);
    let listed = alone.list().await;
    for (name, blocked, extras, version) in [
        ("hooked", "extras", json!(["hooks"]), Value::Null),
        ("asks", "settings", json!(["settings"]), Value::Null),
        ("emptied", "empty", json!([]), Value::Null),
        ("npm", "source", json!([]), Value::Null),
        ("broken", "unreadable", json!([]), Value::Null),
        ("clash", "unreadable", json!([]), json!("3.0.0")),
    ] {
        let now = row(&listed, name);
        assert_eq!(
            now["update"],
            json!({ "version": version, "blocked": blocked, "extras": extras,
                    "addsMcpServers": 0 }),
            "{name}"
        );
        let old = row(&before, name);
        for field in ["installed", "version", "skills", "mcpServers", "agents"] {
            assert_eq!(now[field], old[field], "{field} of {name}");
        }
        let there = alone.inner().store().join("plugins").join(name);
        let there = fs::read_to_string(there.join("skills/a/SKILL.md"));
        assert_eq!(there.unwrap(), SKILL, "{name}");
    }
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn counts_new_mcp_servers() {
    let names = ["more", "fewer", "changed"];
    let one = r#"{"mcpServers":{"one":{"command":"x"}}}"#;
    let files = names.map(|name| at(name, ".mcp.json"));
    let first = files.each_ref().map(|path| (&**path, one));
    let (alone, id) = with_installed(&names, &first).await;
    let more = r#"{"one":{"command":"x"},"two":{"command":"x"},"three":{"command":"x"}}"#;
    let changed = [
        (&*files[0], more),
        (&*files[1], "{}"),
        (&*files[2], r#"{"one":{"command":"y"}}"#),
    ];
    alone.git.commit(&url_of("qa"), &changed);
    assert_eq!(alone.refresh(&id).await, None);
    let listed = alone.list().await;
    for (name, adds) in names.iter().zip([2, 0, 0]) {
        let update = &row(&listed, name)["update"];
        assert_eq!(update["blocked"], Value::Null, "{name}: {update}");
        assert_eq!(update["addsMcpServers"], adds, "{name}");
    }
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn the_name_in_another_case() {
    let alone = Alone::start_with(&["claude"], |_| {}).await;
    let files = [("jira/SKILL.md", SKILL)];
    let id = alone.add("qa", &offering("qa", &["jira"]), &files).await;
    assert_eq!(alone.take(&id, "jira").await, None);
    let mut renamed = offering("qa", &["JIRA"]);
    renamed["plugins"][0]["source"] = json!("./jira");
    alone.publish("qa", &renamed);
    assert_eq!(alone.refresh(&id).await, None);
    let now = row(&alone.list().await, "jira");
    assert_eq!(now["installed"], true);
    assert_eq!(now["update"], Value::Null);
    let changed = [("jira/SKILL.md", "Another way")];
    alone.git.commit(&url_of("qa"), &changed);
    assert_eq!(alone.refresh(&id).await, None);
    let now = row(&alone.list().await, "jira");
    assert_eq!(now["update"], newer(Value::Null));
    alone.plugins.shutdown().await;
}
