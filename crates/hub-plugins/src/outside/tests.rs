use serde_json::{Value, json};

use super::*;
use crate::alone::{Alone, url_of};
use crate::testing::{MCP, SKILL, found, offering, own, row, states, versioned};

#[tokio::test]
async fn installed_outside_the_hub() {
    let alone = Alone::start_with(&["claude", "codex"], |_| {}).await;
    let fake = &alone.fake;
    let offered =
        ["jira", "jenkins", "slack"].map(|name| json!({ "name": name, "source": "./all" }));
    let offered = json!({ "name": "qa", "plugins": offered });
    let files = [("all/skills/a/SKILL.md", SKILL)];
    let id = alone.add("qa", &offered, &files).await;
    alone.put_in_store(&id, "slack", &[("skills/a/SKILL.md", SKILL)]);
    fake.put("claude", found("slack", true, true));
    fake.put("claude", found("jira", false, true));
    fake.put("claude", found("jenkins", true, false));
    fake.put("codex", found("jira", false, false));
    fake.put("codex", found("another", false, true));
    let other_hub = Found {
        from_other_hub: true,
        ..own("slack", Some("alweice-hub-zq81"), "1.0.0", true)
    };
    fake.put("codex", other_hub);

    let theirs = |kind: &str, name: &str, marketplace: &str, enabled: bool, blocked: &str| {
        json!({ "name": name, "marketplace": marketplace, "version": "1.0.0", "enabled": enabled,
                "kind": kind, "project": false, "move": null, "blocked": blocked, "extras": [] })
    };
    assert_eq!(
        alone.outside("claude").await,
        json!({ "error": null, "plugins": [
            theirs("leftover", "jenkins", "alweice-hub-test", false, "leftover"),
            theirs("own", "jira", "elsewhere", true, "no_marketplace"),
        ] })
    );
    assert_eq!(
        alone.outside("codex").await,
        json!({ "error": null, "plugins": [
            theirs("own", "another", "elsewhere", true, "no_marketplace"),
            theirs("own", "jira", "elsewhere", false, "no_marketplace"),
            theirs("other_hub", "slack", "alweice-hub-zq81", true, "other_hub"),
        ] })
    );
    let listed = alone.list().await;
    assert_eq!(states(&listed, "jira"), ["unknown", "unknown"]);
    assert_eq!(states(&listed, "jenkins"), ["unknown", "unknown"]);
    assert_eq!(states(&listed, "slack"), ["on", "unknown"]);
    alone.plugins.shutdown().await;
}

const KINDS: [&str; 3] = ["claude", "codex", "agy"];

async fn moves(alone: &Alone, agent: &str) -> Vec<Value> {
    let answer = alone.outside(agent).await;
    assert_eq!(answer["error"], Value::Null);
    let what = |row: &Value| match &row["move"] {
        Value::Null => row["blocked"].clone(),
        to_move => to_move.clone(),
    };
    let rows = answer["plugins"].as_array().unwrap().iter();
    rows.map(what).collect()
}

fn movable(market: &str, plugin: &str, version: Value, others: &[&str]) -> Value {
    json!({ "marketplace": market, "plugin": plugin, "version": version, "unchecked": false,
            "savedData": false, "unknownSource": false, "alsoHub": false, "stays": null,
            "others": others })
}

fn with(mut row: Value, fields: Value) -> Value {
    for (key, value) in fields.as_object().unwrap() {
        assert!(row.get(key).is_some(), "{key}");
        row[key] = value.clone();
    }
    row
}

#[tokio::test]
async fn says_what_can_be_moved() {
    let alone = Alone::with_ids(&KINDS).await;
    let fake = &alone.fake;
    let mut offered = offering("qa", &["jira", "far"]);
    offered["plugins"][1]["source"] = json!({ "source": "github", "repo": "owner/far" });
    let [there, newer] = ["1.13.0", "1.14.0"].map(versioned);
    let files = [
        ("jira/skills/a/SKILL.md", SKILL),
        ("jira/.claude-plugin/plugin.json", &*there),
    ];
    let id = alone.add("qa", &offered, &files).await;
    fake.put("claude", own("jira", Some("qa"), "1.12.1", true));
    fake.put("codex", own("jira", Some("team-tools"), "1.9.0", false));
    let jira = alone.outside("a").await["plugins"][0].clone();
    assert_eq!(jira["version"], "1.12.1");
    let can_be = movable(&id, "jira", json!("1.13.0"), &["b", "c"]);
    assert_eq!(jira["move"], can_be);
    let jira = alone.outside("b").await["plugins"][0].clone();
    assert_eq!(jira["version"], "1.9.0");
    assert_eq!(jira["marketplace"], "team-tools");
    assert_eq!(jira["blocked"], "no_marketplace");

    fake.put("agy", own("far", Some("qa"), "3.0.0", true));
    let far = movable(&id, "far", Value::Null, &["a", "b"]);
    let far = with(far, json!({ "unchecked": true }));
    assert_eq!(moves(&alone, "c").await, [far]);

    let files = [
        ("skills/a/SKILL.md", SKILL),
        (".claude-plugin/plugin.json", &*there),
    ];
    alone.put_in_store(&id, "jira", &files);
    let files = [("jira/.claude-plugin/plugin.json", &*newer)];
    alone.git.commit(&url_of("qa"), &files);
    assert_eq!(alone.refresh(&id).await, None);
    let update = &row(&alone.list().await, "jira")["update"];
    assert_eq!(update["version"], "1.14.0");
    let there = movable(&id, "jira", json!("1.13.0"), &[]);
    assert_eq!(moves(&alone, "a").await, [there]);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn says_why_nothing_can_be_moved() {
    let alone = Alone::with_ids(&["claude", "agy"]).await;
    alone.fake.have_one_per_name("agy");
    let names = ["extra", "taken", "nobody", "left"];
    let files = [
        ("extra/skills/a/SKILL.md", SKILL),
        ("taken/skills/a/SKILL.md", SKILL),
        ("nobody/skills/a/SKILL.md", SKILL),
        ("left/skills/a/SKILL.md", SKILL),
        ("extra/agents/x.md", "x"),
    ];
    alone.add("qa", &offering("qa", &names), &files).await;
    alone.put_in_store("01ANOTHER", "taken", &[("skills/a/SKILL.md", SKILL)]);
    for name in ["extra", "taken"] {
        alone
            .fake
            .put("claude", own(name, Some("qa"), "1.0.0", true));
        alone.fake.put("agy", own(name, None, "1.0.0", true));
    }
    alone.fake.put("claude", found("left", true, true));
    let why = moves(&alone, "a").await;
    assert_eq!(why, ["extras", "leftover", "same_name"]);
    assert_eq!(moves(&alone, "b").await, ["extras", "same_name"]);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn an_agent_that_does_not_say_where_it_came_from() {
    let alone = Alone::with_ids(&["agy"]).await;
    alone.fake.have_one_per_name("agy");
    let one = alone.add_jira("one").await;
    alone.add_jira("two").await;
    alone.fake.put("agy", own("jira", None, "1.0.0", true));
    let listed = alone.list().await;
    let mut rows = listed["plugins"].as_array().unwrap().iter();
    let of_one = rows.find(|row| row["marketplace"] == one.as_str());
    let version = of_one.unwrap()["version"].clone();
    let there = movable(&one, "jira", version, &[]);
    let there = with(there, json!({ "unknownSource": true }));
    assert_eq!(moves(&alone, "a").await, [there]);

    alone.fake.take("agy", "jira");
    alone.fake.put("agy", own("Jira", None, "1.0.0", true));
    assert_eq!(moves(&alone, "a").await, ["unknown_source"]);
    alone.plugins.shutdown().await;
}

async fn one_agent() -> (Alone, String) {
    let alone = Alone::with_ids(&["claude"]).await;
    let files = [("jira/skills/a/SKILL.md", SKILL), ("jira/.mcp.json", MCP)];
    let id = alone.add("qa", &offering("qa", &["jira"]), &files).await;
    (alone, id)
}

#[tokio::test]
async fn why_an_agent_is_not_moved() {
    let (alone, _) = one_agent().await;
    let fake = &alone.fake;
    let other_hub = Found {
        from_other_hub: true,
        ..own("jira", Some("alweice-hub-zq81"), "1.0.0", true)
    };
    fake.put("claude", other_hub.clone());
    assert_eq!(moves(&alone, "a").await, ["other_hub"]);
    fake.cannot_use("claude", "odd");
    assert_eq!(moves(&alone, "a").await, ["other_hub"]);
    fake.take("claude", "jira");
    fake.put("claude", own("jira", Some("qa"), "1.0.0", true));
    assert_eq!(moves(&alone, "a").await, ["cant_use"]);
    fake.put("claude", other_hub);
    assert_eq!(moves(&alone, "a").await, ["other_hub", "cant_use"]);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn several_copies_in_one_agent() {
    let (alone, market) = one_agent().await;
    let fake = &alone.fake;
    fake.save_data("claude", "jira", "elsewhere");
    fake.put("claude", own("jira", Some("elsewhere"), "0.9.0", true));
    fake.put("claude", own("jira", Some("another"), "0.8.0", true));
    let blocked = [json!("no_marketplace"), json!("no_marketplace")];
    assert_eq!(moves(&alone, "a").await, blocked);

    fake.put("claude", own("jira", Some("qa"), "1.0.0", false));
    let shown = moves(&alone, "a").await;
    assert_eq!(shown[..2], blocked);
    let there = movable(&market, "jira", shown[2]["version"].clone(), &[]);
    let there = with(there, json!({ "stays": "another" }));
    assert_eq!(shown[2], there);

    fake.save_data("claude", "jira", "qa");
    alone.put_in_store(&market, "jira", &[("skills/a/SKILL.md", SKILL)]);
    fake.put("claude", found("jira", true, true));
    let shown = moves(&alone, "a").await;
    let version = &shown[2]["version"];
    let fields = json!({ "savedData": true, "alsoHub": true, "version": version });
    assert_eq!(shown[2], with(there, fields));
    alone.plugins.shutdown().await;
}
