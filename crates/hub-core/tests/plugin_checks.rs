//! Whether an installed plugin has a newer version, and looking for one (PRD-55). Marketplaces
//! are Git repositories on this machine and the agents' plugins are in memory
//! (`common::plugins`); no real CLI and no real account is ever touched.

#![cfg(feature = "test-hooks")]

mod common;

use std::fs;

use common::machines::browser;
use common::plugins::{
    INSTALLED, Repo, SKILL, add, core_with_agents, ended, install as put_in_store, list,
    marketplaces, plugins_dir, refresh, row, started, store, write,
};
use common::{TestCore, sign_in};
use serde_json::{Value, json};

const MCP: &str = r#"{"mcpServers":{"one":{"command":"x"}}}"#;

/// A marketplace called `qa` offering each of `plugins` from the folder of its name.
fn offering(plugins: &[&str]) -> Value {
    let plugin = |name: &&str| json!({ "name": name, "source": format!("./{name}") });
    let plugins: Vec<Value> = plugins.iter().map(plugin).collect();
    json!({ "name": "qa", "plugins": plugins })
}

fn manifest(version: &str) -> String {
    json!({ "version": version }).to_string()
}

/// `rel` in the plugin `name`, as [`offering`] has it.
fn at(name: &str, rel: &str) -> String {
    format!("{name}/{rel}")
}

const MANIFEST: &str = ".claude-plugin/plugin.json";

/// The marketplace `qa` with these plugins, each with one skill.
fn market(c: &TestCore, plugins: &[&str]) -> Repo {
    let files: Vec<String> = plugins
        .iter()
        .map(|name| at(name, "skills/a/SKILL.md"))
        .collect();
    let files: Vec<(&str, &str)> = files.iter().map(|path| (path.as_str(), SKILL)).collect();
    Repo::market(c, "qa", &offering(plugins), &files)
}

/// Installs the plugin, which works.
fn install(c: &TestCore, cookie: &str, marketplace: &str, plugin: &str) {
    let body = json!({ "marketplace": marketplace, "plugin": plugin }).to_string();
    let id = started(&browser(c, cookie, "POST", INSTALLED, Some(&body)));
    assert_eq!(ended(c, cookie, &id), None, "{plugin}");
}

/// Downloads the marketplace again, which works.
fn refreshed(c: &TestCore, cookie: &str, id: &str) {
    let job = started(&refresh(c, cookie, id));
    assert_eq!(ended(c, cookie, &job), None);
}

fn update(c: &TestCore, cookie: &str, name: &str) -> Value {
    row(&list(c, cookie), name)["update"].clone()
}

fn newer(version: Value) -> Value {
    json!({ "version": version, "blocked": null, "extras": [], "addsMcpServers": 0 })
}

#[test]
fn says_there_is_a_newer_one() {
    let (c, cookie, _, _) = core_with_agents(&["claude"]);
    let names = ["raised", "same", "none"];
    let repo = market(&c, &names);
    repo.commit(&[
        (&at("raised", MANIFEST), &manifest("1.12.1")),
        (&at("same", MANIFEST), &manifest("2.0.0")),
    ]);
    let id = add(&c, &cookie, &repo.url());
    for name in names {
        install(&c, &cookie, &id, name);
        assert_eq!(update(&c, &cookie, name), Value::Null, "{name}");
    }
    repo.commit(&[
        (&at("raised", MANIFEST), &manifest("1.13.0")),
        (&at("same", "skills/a/SKILL.md"), "Another way"),
        (&at("none", "skills/a/SKILL.md"), "Another way"),
    ]);
    refreshed(&c, &cookie, &id);
    let listed = list(&c, &cookie);
    for (name, version) in [
        ("raised", json!("1.13.0")),
        ("same", json!("2.0.0")),
        ("none", Value::Null),
    ] {
        let row = row(&listed, name);
        assert_eq!(row["update"], newer(version), "{name}");
        assert_eq!(row["updateError"], Value::Null);
    }
    // What is shown is still the installed one.
    assert_eq!(row(&listed, "raised")["version"], "1.12.1");
}

#[test]
fn says_nothing_without_a_newer_one() {
    let (c, cookie, _, _) = core_with_agents(&["claude"]);
    let repo = market(&c, &["kept", "bare", "away", "taken", "gone"]);
    repo.commit(&[(&at("kept", MANIFEST), &manifest("1.0.0"))]);
    let id = add(&c, &cookie, &repo.url());
    for name in ["kept", "bare", "gone"] {
        install(&c, &cookie, &id, name);
    }
    put_in_store(&c, "01ANOTHER", "taken", &[("skills/a/SKILL.md", "x")]);
    let changed = [
        (at("away", "skills/a/SKILL.md"), "Another way"),
        (at("taken", "skills/a/SKILL.md"), "Another way"),
        ("README.md".to_string(), "x"),
    ];
    let changed: Vec<(&str, &str)> = changed.iter().map(|(rel, x)| (&**rel, *x)).collect();
    repo.commit(&changed);
    repo.offer(&offering(&["kept", "bare", "away", "taken"]));
    refreshed(&c, &cookie, &id);
    let listed = list(&c, &cookie);
    for plugin in listed["plugins"].as_array().unwrap() {
        assert_eq!(plugin["update"], Value::Null, "{plugin}");
    }
    assert_eq!(row(&listed, "gone")["installed"], true);
}

#[test]
fn a_newer_one_that_cannot_be_installed() {
    let (c, cookie, _, _) = core_with_agents(&["claude"]);
    let names = ["hooked", "asks", "emptied", "npm", "broken", "clash"];
    let repo = market(&c, &names);
    let id = add(&c, &cookie, &repo.url());
    for name in names {
        install(&c, &cookie, &id, name);
    }
    let before = list(&c, &cookie);

    let mut offered = offering(&names);
    offered["plugins"][1]["userConfig"] = json!({ "token": {} });
    offered["plugins"][3]["source"] = json!({ "source": "npm", "package": "x" });
    offered["plugins"][5]["skills"] = json!("./more");
    fs::remove_dir_all(repo.dir.join("emptied/skills")).unwrap();
    repo.commit(&[
        (&at("hooked", "hooks/hooks.json"), "{}"),
        (&at("emptied", "README.md"), "x"),
        (&at("broken", MANIFEST), "{"),
        (&at("clash", "more/a/SKILL.md"), SKILL),
        (&at("clash", MANIFEST), &manifest("3.0.0")),
    ]);
    repo.offer(&offered);
    refreshed(&c, &cookie, &id);
    let listed = list(&c, &cookie);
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
        let kept = store(&c).join("plugins").join(name);
        let kept = fs::read_to_string(kept.join("skills/a/SKILL.md"));
        assert_eq!(kept.unwrap(), SKILL, "{name}");
    }
}

#[test]
fn counts_new_mcp_servers() {
    let (c, cookie, _, _) = core_with_agents(&["claude"]);
    let names = ["more", "fewer", "changed"];
    let repo = market(&c, &names);
    let files = names.map(|name| at(name, ".mcp.json"));
    repo.commit(&files.each_ref().map(|path| (path.as_str(), MCP)));
    let id = add(&c, &cookie, &repo.url());
    for name in names {
        install(&c, &cookie, &id, name);
    }
    repo.commit(&[
        (
            &files[0],
            r#"{"one":{"command":"x"},"two":{"command":"x"},"three":{"command":"x"}}"#,
        ),
        (&files[1], "{}"),
        (&files[2], r#"{"one":{"command":"y"}}"#),
    ]);
    refreshed(&c, &cookie, &id);
    for (name, adds) in names.iter().zip([2, 0, 0]) {
        let update = update(&c, &cookie, name);
        assert_eq!(update["blocked"], Value::Null, "{name}: {update}");
        assert_eq!(update["addsMcpServers"], adds, "{name}");
    }
}

#[test]
fn the_name_in_another_case() {
    let (c, cookie, _, _) = core_with_agents(&["claude"]);
    // The plugin is one skill: its name is in the paths too.
    let repo = Repo::market(&c, "qa", &offering(&["jira"]), &[("jira/SKILL.md", SKILL)]);
    let id = add(&c, &cookie, &repo.url());
    install(&c, &cookie, &id, "jira");
    let mut renamed = offering(&["JIRA"]);
    renamed["plugins"][0]["source"] = json!("./jira");
    repo.offer(&renamed);
    refreshed(&c, &cookie, &id);
    let now = row(&list(&c, &cookie), "jira");
    assert_eq!(now["installed"], true);
    assert_eq!(now["update"], Value::Null);
    repo.commit(&[("jira/SKILL.md", "Another way")]);
    refreshed(&c, &cookie, &id);
    assert_eq!(update(&c, &cookie, "jira"), newer(Value::Null));
}

#[test]
fn looks_only_once() {
    let (c, cookie, _, _) = core_with_agents(&["claude"]);
    let repo = market(&c, &["same", "other"]);
    let id = add(&c, &cookie, &repo.url());
    for name in ["same", "other"] {
        install(&c, &cookie, &id, name);
    }
    repo.commit(&[(&at("other", "x.md"), "x")]);
    refreshed(&c, &cookie, &id);
    let looked = || ["same", "other"].map(|name| update(&c, &cookie, name));
    let first = looked();
    assert_eq!(first, [Value::Null, newer(Value::Null)]);
    let folder = plugins_dir(&c, "marketplaces").join(&id);
    write(&folder, "same/x.md", "x");
    fs::remove_file(folder.join("other/x.md")).unwrap();
    assert_eq!(looked(), first);
}

#[test]
fn files_left_in_the_store_are_no_update() {
    let (mut c, cookie, _, _) = core_with_agents(&["claude"]);
    let id = add(&c, &cookie, &market(&c, &["jira"]).url());
    install(&c, &cookie, &id, "jira");
    let folder = store(&c).join("plugins").join("jira");
    write(&folder, "skills/a/__pycache__/x.pyc", "x");
    write(&folder, "skills/a/SKILL.md", "Changed");
    assert_eq!(update(&c, &cookie, "jira"), Value::Null);
    c.restart();
    let cookie = sign_in(&c);
    assert_eq!(update(&c, &cookie, "jira"), Value::Null);
}

#[test]
fn a_plugin_packed_before_there_were_ids() {
    let (c, cookie, _, _) = core_with_agents(&["claude"]);
    let names = ["bare", "versioned"];
    let repo = market(&c, &names);
    repo.commit(&[(&at("versioned", MANIFEST), &manifest("1.0.0"))]);
    let id = add(&c, &cookie, &repo.url());
    let markers = names.map(|name| {
        install(&c, &cookie, &id, name);
        let path = store(&c).join("plugins").join(name);
        let path = path.join(".alweice-hub.json");
        let mut marker: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        marker.as_object_mut().unwrap().remove("content").unwrap();
        let text = marker.to_string();
        fs::write(&path, &text).unwrap();
        (path, text)
    });
    let first = marketplaces(&c)[0]["commit"].clone();
    for name in names {
        assert_eq!(update(&c, &cookie, name), Value::Null, "{name}");
    }
    repo.commit(&[("README.md", "x")]);
    refreshed(&c, &cookie, &id);
    assert_ne!(marketplaces(&c)[0]["commit"], first);
    for name in names {
        assert_eq!(update(&c, &cookie, name), Value::Null, "{name}");
    }
    let changed = names.map(|name| at(name, "skills/a/SKILL.md"));
    repo.commit(&changed.each_ref().map(|path| (path.as_str(), "Another")));
    refreshed(&c, &cookie, &id);
    assert_eq!(update(&c, &cookie, "bare"), newer(Value::Null));
    assert_eq!(update(&c, &cookie, "versioned"), newer(json!("1.0.0")));
    for (path, text) in markers {
        assert_eq!(fs::read_to_string(path).unwrap(), text);
    }
}
