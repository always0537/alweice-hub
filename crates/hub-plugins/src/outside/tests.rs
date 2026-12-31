use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::*;
use crate::alone::projects::{LOCAL, TEAM, copy};
use crate::alone::{Alone, OFFERED, url_of};
use crate::testing::{CANNOT, MCP, SKILL, found, offering, own, row, states, versioned, write};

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
const SKILLS: [(&str, &str); 1] = [("skills/a/SKILL.md", SKILL)];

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

async fn theirs(alone: &Alone, agent: &str) -> Vec<Value> {
    let listed = alone.outside(agent).await;
    assert_eq!(listed["error"], Value::Null);
    let rows = listed["plugins"].as_array().unwrap().clone();
    for row in &rows {
        assert_ne!(row["move"].is_null(), row["blocked"].is_null(), "{row}");
        let has_extras = row["extras"] != json!([]);
        assert_eq!(has_extras, row["blocked"] == "extras", "{row}");
        assert_eq!(row["project"], false);
    }
    rows
}

async fn blocked(alone: &Alone, agent: &str) -> Vec<String> {
    let rows = theirs(alone, agent).await.into_iter();
    let text = |row: Value| {
        let why = row["blocked"].as_str().unwrap_or("move").to_string();
        format!("{}: {why}", row["name"].as_str().unwrap())
    };
    rows.map(text).collect()
}

pub(crate) async fn offer_what_cannot(alone: &Alone) {
    let mut offered = offering("more", &CANNOT.map(|(name, ..)| name));
    for plugin in offered["plugins"].as_array_mut().unwrap() {
        match plugin["name"].as_str().unwrap() {
            "needs-settings" => plugin["userConfig"] = json!({ "token": {} }),
            "needs-others" => plugin["dependencies"] = json!(["other"]),
            "npm" => plugin["source"] = json!({ "source": "npm", "package": "x" }),
            _ => {}
        }
    }
    let files = CANNOT.iter().flat_map(|(name, files, _)| {
        let of_it = files.iter();
        of_it.map(move |(path, text)| (format!("{name}/{path}"), *text))
    });
    let files: Vec<(String, &str)> = files.collect();
    let files: Vec<(&str, &str)> = files.iter().map(|(path, text)| (&**path, *text)).collect();
    alone.add("more", &offered, &files).await;
    alone.put_in_store("01ANOTHER", "taken", &SKILLS);
}

#[tokio::test]
async fn why_a_copy_cannot_be_moved() {
    let (alone, id) = Alone::with_two_offered(&KINDS, |_| {}).await;
    let fake = &alone.fake;
    offer_what_cannot(&alone).await;
    for (name, ..) in CANNOT {
        fake.put("claude", own(name, Some("more"), "1.0.0", true));
        fake.put("agy", own(name, None, "1.0.0", false));
    }
    let mut cannot = CANNOT.map(|(name, _, why)| format!("{name}: {why}"));
    cannot.sort();
    assert_eq!(blocked(&alone, "claude").await, cannot);
    assert_eq!(blocked(&alone, "agy").await, cannot);
    let rows = theirs(&alone, "claude").await;
    let extra = rows.iter().find(|row| row["name"] == "with-agents");
    assert_eq!(
        *extra.unwrap(),
        json!({ "name": "with-agents", "marketplace": "more", "version": "1.0.0", "enabled": true,
                "kind": "own", "project": false, "move": null, "blocked": "extras",
                "extras": ["agents"] })
    );

    for kind in ["claude", "agy"] {
        fake.reset(kind);
    }
    let other_hub = |from: Option<&str>| Found {
        from_other_hub: true,
        ..own("jira", from, "1.0.0", true)
    };
    fake.put("claude", found("left", true, true));
    fake.put("claude", other_hub(Some("alweice-hub-zq81")));
    fake.put("claude", own("jira", Some("nobodys"), "1.0.0", true));
    fake.put("claude", own("Jira", Some("qa"), "1.0.0", true));
    fake.put("claude", own("other", Some("qa"), "1.0.0", true));
    let rows = theirs(&alone, "claude").await;
    let texts = rows.iter().map(|row| {
        let text = |key: &str| row[key].as_str().unwrap().to_string();
        [text("name"), text("kind"), text("blocked")].join(" ")
    });
    assert_eq!(
        texts.collect::<Vec<_>>(),
        [
            "jira other_hub other_hub",
            "jira own no_marketplace",
            "Jira own not_offered",
            "left leftover leftover",
            "other own not_offered",
        ]
    );
    fake.put("agy", other_hub(None));
    fake.put("agy", own("Wiki", None, "1.0.0", true));
    let of_agy = ["jira: other_hub", "Wiki: unknown_source"];
    assert_eq!(blocked(&alone, "agy").await, of_agy);

    alone.git.commit(&url_of("qa"), &[("wiki/.mcp.json", MCP)]);
    assert_eq!(alone.refresh(&id).await, None);
    for (kind, from) in [("claude", Some("qa")), ("agy", None)] {
        fake.reset(kind);
        fake.put(kind, own("wiki", from, "1.0.0", true));
        assert_eq!(blocked(&alone, kind).await, ["wiki: move"]);
        fake.cannot_use(kind, "odd");
        assert_eq!(blocked(&alone, kind).await, ["wiki: cant_use"]);
    }
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_copy_that_can_be_moved() {
    let (alone, id) = Alone::with_two_offered(&KINDS, |_| {}).await;
    let fake = &alone.fake;
    let version = [("jira/.claude-plugin/plugin.json", r#"{"version":"3.0.0"}"#)];
    alone.git.commit(&url_of("qa"), &version);
    assert_eq!(alone.refresh(&id).await, None);
    let mut far = offering("far", &["far"]);
    far["plugins"][0]["source"] = json!({ "source": "github", "repo": "owner/far" });
    let elsewhere = alone.add("far", &far, &[]).await;
    fake.put("claude", own("jira", Some("qa"), "1.0.0", false));
    fake.put("claude", own("jira", Some("another"), "0.9.0", true));
    fake.put("claude", own("far", Some("far"), "1.0.0", true));
    fake.save_data("claude", "jira", "qa");
    fake.put("codex", own("jira", Some("qa"), "1.0.0", true));
    let rows = theirs(&alone, "claude").await;
    let to_move: Vec<&Value> = rows.iter().map(|row| &row["move"]).collect();
    let others = json!(["agy", "codex"]);
    assert_eq!(
        to_move,
        [
            &json!({ "marketplace": elsewhere, "plugin": "far", "version": null, "unchecked": true,
                     "savedData": false, "unknownSource": false, "alsoHub": false, "stays": null,
                     "others": others }),
            &Value::Null,
            &json!({ "marketplace": id, "plugin": "jira", "version": "3.0.0",
                     "unchecked": false, "savedData": true, "unknownSource": false,
                     "alsoHub": false, "stays": "another", "others": others }),
        ]
    );
    assert_eq!(rows[1]["blocked"], "no_marketplace");

    let take = async |to_move: &Value, agent: &str| {
        let [from, plugin] = ["marketplace", "plugin"].map(|key| to_move[key].as_str().unwrap());
        assert_eq!(alone.move_of(from, plugin, &[agent]).await, None);
    };
    take(to_move[2], "claude").await;
    assert_eq!(alone.hubs_copies("claude"), ["jira off"]);
    assert!(alone.hubs_copies("codex").is_empty());

    let rows = theirs(&alone, "codex").await;
    let there = &rows[0]["move"];
    assert_eq!(there["others"], json!([]));
    assert_eq!(there["alsoHub"], false);
    alone.put("codex", "jira", true);
    let rows = theirs(&alone, "codex").await;
    assert_eq!(rows[0]["move"]["alsoHub"], true);
    take(&rows[0]["move"], "codex").await;
    assert!(theirs(&alone, "codex").await.is_empty());

    offer_what_cannot(&alone).await;
    let files = ["with-agents/skills/a/SKILL.md", "jira/skills/a/SKILL.md"];
    let files = files.map(|path| (path, SKILL));
    let offered = offering("last", &["with-agents", "jira"]);
    let last = alone.add("last", &offered, &files).await;
    assert_eq!(alone.switch("jira", "agy", false).await, None);
    fake.put("agy", own("with-agents", None, "1.0.0", true));
    fake.put("agy", own("jira", None, "1.0.0", true));
    let rows = theirs(&alone, "agy").await;
    let from = |row: &Value| row["move"]["marketplace"].clone();
    assert_eq!(from(&rows[0]), id.as_str());
    assert_eq!(from(&rows[1]), last.as_str());
    assert_eq!(rows[1]["move"]["unknownSource"], true);
    assert_eq!(rows[1]["marketplace"], Value::Null);
    take(&rows[1]["move"], "agy").await;
    assert_eq!(alone.hubs_copies("agy"), ["with-agents on"]);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn asks_one_agent() {
    let (alone, _) = Alone::with_two_offered(&KINDS, |_| {}).await;
    let fake = &alone.fake;
    fake.put("codex", own("jira", Some("qa"), "1.0.0", true));
    let held = fake.hold("claude", "list");
    let meanwhile = async {
        alone.held_at("claude", "list").await;
        let calls = fake.calls();
        assert_eq!(blocked(&alone, "codex").await, ["jira: move"]);
        assert_eq!(fake.calls()[calls.len()..], ["codex list"]);
        held.add_permits(9);
    };
    let (slow, ()) = tokio::join!(theirs(&alone, "claude"), meanwhile);
    assert!(slow.is_empty());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn an_agent_that_cannot_be_read() {
    let (alone, _) = Alone::with_two_offered(&KINDS, |_| {}).await;
    let fake = &alone.fake;
    fake.put("claude", own("jira", Some("qa"), "1.0.0", true));
    fake.fail("claude", "list", "claude said no to me@example.com");
    let listed = alone.outside("claude").await;
    let why = "claude said no to [email]";
    assert_eq!(listed, json!({ "error": why, "plugins": [] }));

    alone.remove_cli("agy");
    let reason = alone.list().await["agents"][0]["reason"].clone();
    assert!(reason.is_string());
    let calls = fake.calls();
    let listed = alone.outside("agy").await;
    assert_eq!(listed, json!({ "error": reason, "plugins": [] }));
    assert_eq!(fake.calls(), calls);

    let nobody = alone.plugins.outside("none", None).await;
    assert!(nobody.unwrap().is_none());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn reading_an_agent_keeps_and_puts_back() {
    let (alone, id) = Alone::with_two_offered(&KINDS, |_| {}).await;
    alone.put_in_store(&id, "jira", &SKILLS);
    alone.put("claude", "jira", true);
    alone.take_events();
    assert!(theirs(&alone, "claude").await.is_empty());
    assert_eq!(alone.set().await, ["claude jira on"]);
    assert_eq!(alone.take_events(), [json!({ "done": true })]);
    theirs(&alone, "claude").await;
    assert_eq!(alone.take_events(), [Value::Null; 0]);
    assert!(alone.changes_in_agents().is_empty());

    alone.change_in_agent("claude", "jira", Some(false));
    theirs(&alone, "claude").await;
    alone.quiet().await;
    assert_eq!(alone.hubs_copies("claude"), ["jira on"]);
    assert!(alone.set().await.contains(&"claude jira on".to_string()));
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_copy_of_one_that_is_not_offered_any_more() {
    let not_listed = async |alone: &Alone, id: &str| {
        alone.publish("qa", &offering("qa", &["wiki"]));
        assert_eq!(alone.refresh(id).await, None);
    };
    let not_read = async |alone: &Alone, id: &str| {
        let folder = alone.inner().marketplaces().join(id);
        fs::remove_file(folder.join(OFFERED)).unwrap();
        assert!(alone.list().await["marketplaces"][0]["error"].is_string());
    };
    for is_read in [true, false] {
        let (alone, id) = Alone::with_two_offered(&KINDS, |_| {}).await;
        alone.put_in_store(&id, "jira", &SKILLS);
        match is_read {
            true => not_listed(&alone, &id).await,
            false => not_read(&alone, &id).await,
        }
        for (kind, from, why) in [
            ("claude", Some("qa"), "not_offered"),
            ("agy", None, "unknown_source"),
        ] {
            alone.fake.put(kind, own("Jira", from, "1.0.0", true));
            assert_eq!(blocked(&alone, kind).await, [format!("Jira: {why}")]);
            alone.fake.reset(kind);

            alone.fake.put(kind, own("jira", from, "1.0.0", true));
            let rows = theirs(&alone, kind).await;
            let to_move = &rows[0]["move"];
            assert_eq!(to_move["marketplace"], id.as_str(), "{}", rows[0]);
            assert_eq!(to_move["others"], json!([]));
            assert_eq!(alone.move_in(&[kind]).await, None);
            assert_eq!(alone.hubs_copies(kind), ["jira on"]);
            assert!(theirs(&alone, kind).await.is_empty());
        }
        alone.plugins.shutdown().await;
    }
}

async fn in_project(alone: &Alone, agent: &str, root: &Path) -> Vec<Value> {
    let listed = alone.outside_in(agent, root).await;
    assert_eq!(listed["error"], Value::Null);
    let rows = listed["plugins"].as_array().unwrap().clone();
    for row in &rows {
        assert_ne!(row["move"].is_null(), row["blocked"].is_null(), "{row}");
        let has_extras = row["extras"] != json!([]);
        assert_eq!(has_extras, row["blocked"] == "extras", "{row}");
    }
    rows
}

async fn blocked_in(alone: &Alone, agent: &str, root: &Path) -> Vec<String> {
    let rows = in_project(alone, agent, root).await.into_iter();
    let rows = rows.filter(|row| row["project"] == true);
    let text = |row: Value| {
        let why = row["blocked"].as_str().unwrap_or("move").to_string();
        format!("{}: {why}", row["name"].as_str().unwrap())
    };
    rows.map(text).collect()
}

async fn with_project() -> (Alone, String, PathBuf) {
    let (alone, id) = Alone::with_two_offered(&KINDS, |_| {}).await;
    let root = alone.new_repo("one");
    alone.work_in(&[&root]).await;
    (alone, id, root)
}

#[tokio::test]
async fn lists_the_projects_own() {
    let (alone, id, root) = with_project().await;
    let fake = &alone.fake;
    let put = |copy| fake.put_in_project("claude", &root, copy);
    fake.put("claude", own("wiki", Some("elsewhere"), "0.9.0", true));
    put(copy("wiki", "qa", false, &[TEAM]));
    put(copy("jira", "qa", true, &[LOCAL, TEAM]));
    fake.save_data("claude", "jira", "qa");
    let calls = fake.calls().len();
    let of_account = json!({ "name": "wiki", "marketplace": "elsewhere", "version": "0.9.0",
                             "enabled": true, "kind": "own", "project": false, "move": null,
                             "blocked": "no_marketplace", "extras": [] });
    let without = json!({ "error": null, "plugins": [of_account] });
    assert_eq!(alone.outside("claude").await, without);
    assert_eq!(fake.calls()[calls..], ["claude list"]);

    let to_move = json!({ "marketplace": id, "plugin": "jira", "version": null,
                          "unchecked": false, "savedData": true, "unknownSource": false,
                          "alsoHub": false, "stays": null, "others": ["agy", "codex"] });
    let jira = json!({ "name": "jira", "marketplace": "qa", "version": "1.0.0", "enabled": true,
                       "kind": "own", "project": true, "move": to_move, "blocked": null,
                       "extras": [] });
    let wiki = json!({ "name": "wiki", "marketplace": "qa", "version": "1.0.0", "enabled": false,
                       "kind": "own", "project": true, "move": null, "blocked": "own_copy",
                       "extras": [] });
    assert_eq!(alone.git.looks_for_tracked(), 0);
    let rows = in_project(&alone, "claude", &root).await;
    assert_eq!(rows, [of_account.clone(), jira, wiki]);
    assert_eq!(alone.git.looks_for_tracked(), 1);

    let methods = ["list", "list_project"];
    let held = methods.map(|method| fake.hold("claude", method));
    let let_both_go = async {
        for method in methods {
            alone.held_at("claude", method).await;
        }
        held.iter().for_each(|held| held.add_permits(9));
    };
    let (rows, ()) = tokio::join!(in_project(&alone, "claude", &root), let_both_go);
    assert_eq!(rows.len(), 3);

    alone.put_in_store(&id, "jira", &SKILLS);
    fake.put("claude", found("jira", true, false));
    let rows = in_project(&alone, "claude", &root).await;
    assert_eq!(rows[1]["move"]["alsoHub"], true);
    assert_eq!(rows[1]["move"]["others"], json!([]));

    fake.clear_project("claude", &root);
    let looks = alone.git.looks_for_tracked();
    assert_eq!(in_project(&alone, "claude", &root).await, [of_account]);
    assert_eq!(alone.git.looks_for_tracked(), looks);

    fake.fail("claude", "list_project", "it cannot be read");
    let failed = json!({ "error": "it cannot be read", "plugins": [] });
    assert_eq!(alone.outside_in("claude", &root).await, failed);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn why_a_projects_copy_cannot_be_moved() {
    let (alone, _, root) = with_project().await;
    let fake = &alone.fake;
    let put = |copy| fake.put_in_project("claude", &root, copy);
    offer_what_cannot(&alone).await;
    for (name, ..) in CANNOT {
        put(copy(name, "more", true, &[LOCAL]));
    }
    let mut of_market = CANNOT.map(|(name, _, why)| format!("{name}: {why}"));
    of_market.sort();
    let blocked = async || blocked_in(&alone, "claude", &root).await;
    assert_eq!(blocked().await, of_market);

    alone.git.track(&root, &[TEAM]);
    fake.clear_project("claude", &root);
    let other_hub = |files: &[&str]| {
        let mut other = copy("a", "alweice-hub-zq81", true, files);
        other.found.from_other_hub = true;
        other
    };
    put(other_hub(&[]));
    put(other_hub(&[TEAM]));
    put(copy("b", "nobodys", true, &[LOCAL, TEAM]));
    put(copy("c", "nobodys", true, &[LOCAL]));
    put(copy("d", "qa", true, &[LOCAL]));
    put(copy("wiki", "qa", true, &[LOCAL]));
    put(copy("jira", "qa", true, &[LOCAL]));
    fake.put("claude", own("wiki", Some("qa"), "1.0.0", true));
    let and = |jira: &str| {
        let first = [
            "a: agent_folder",
            "a: other_hub",
            "b: tracked",
            "c: no_marketplace",
            "d: not_offered",
        ];
        let first = first.map(str::to_string).into_iter();
        let last = [format!("jira: {jira}"), "wiki: own_copy".to_string()];
        first.chain(last).collect::<Vec<String>>()
    };
    assert_eq!(blocked().await, and("move"));
    for (makes, code) in [
        ("busy", "busy"),
        ("link", "link"),
        ("the disk is full", "failed"),
    ] {
        fake.fail("claude", "plan_project", makes);
        assert_eq!(blocked().await, and(code));
    }
    fake.mend("claude", "plan_project");
    write(&root, LOCAL, "{ // mine\n}");
    assert_eq!(blocked().await, and("project_unreadable"));

    write(&root, LOCAL, "{}");
    fake.clear_project("claude", &root);
    put(copy("jira", "qa", true, &[TEAM]));
    for (tracked, jira) in [
        (&[LOCAL, TEAM][..], "jira: tracked"),
        (&[LOCAL], "jira: tracked"),
        (&[], "jira: move"),
    ] {
        alone.git.track(&root, tracked);
        assert_eq!(blocked().await, [jira]);
    }
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_projects_copy_beside_the_agents_own() {
    let (alone, id, root) = with_project().await;
    let fake = &alone.fake;
    let wiki = || copy("wiki", "qa", true, &[LOCAL]);
    let put = |copy| fake.put_in_project("claude", &root, copy);
    put(copy("jira", "qa", true, &[TEAM]));
    fake.put("claude", own("jira", Some("elsewhere"), "1.0.0", true));
    let blocked = async || blocked_in(&alone, "claude", &root).await;
    assert_eq!(blocked().await, ["jira: own_copy"]);
    alone.put_in_store(&id, "jira", &SKILLS);
    fake.put("claude", found("jira", true, false));
    assert_eq!(blocked().await, ["jira: move"]);

    let folder = ProjectCopy {
        found: own("jira", None, "1.0.0", true),
        files: Vec::new(),
    };
    fake.put_in_project("agy", &root, folder);
    let of_agy = blocked_in(&alone, "agy", &root).await;
    assert_eq!(of_agy, ["jira: agent_folder"]);

    let (home, away) = (alone.home(), alone.new_dir("away"));
    alone.work_in(&[&home, &away]).await;
    assert!(alone.default_dir("claude").starts_with(&home));
    fake.reset("claude");
    for root in [&home, &away] {
        fake.put_in_project("claude", root, wiki());
    }
    let at_home = blocked_in(&alone, "claude", &home).await;
    assert_eq!(at_home, ["wiki: account_folder"]);
    let when_away = blocked_in(&alone, "claude", &away).await;
    assert_eq!(when_away, ["wiki: move"]);
    fs::remove_dir(&away).unwrap();
    let when_gone = blocked_in(&alone, "claude", &away).await;
    assert_eq!(when_gone, ["wiki: missing"]);

    let files = [SKILLS[0], (".mcp.json", MCP)];
    alone.put_in_store(&id, "wiki", &files);
    fake.cannot_use("claude", "odd");
    put(wiki());
    assert_eq!(blocked().await, ["jira: move", "wiki: cant_use"]);
    alone.plugins.shutdown().await;
}
