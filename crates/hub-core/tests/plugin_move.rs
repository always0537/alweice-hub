//! Moving plugins users installed in their agents themselves to the Hub (PRD-55). Marketplaces
//! are Git repositories on this machine and the agents' plugins are in memory
//! (`common::plugins`); no real CLI and no real account is ever touched.

#![cfg(feature = "test-hooks")]

mod common;

use common::TestCore;
use common::plugins::{
    FakePlugins, Repo, SKILL, add, core_with_agents, ended, found, install as put_in_store, list,
    marketplaces, own, refresh, row, started,
};
use hub_agent::plugins::Found;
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
