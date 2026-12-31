use std::fs;

use hub_agent_base::plugins::Found;
use serde_json::{Value, json};

use crate::alone::Alone;
use crate::alone::projects::key_of;
use crate::folder::tests::link;
use crate::testing::{MCP, SKILL, found, names_in, write};

const KINDS: [&str; 3] = ["claude", "codex", "agy"];

#[tokio::test]
async fn what_the_hub_turned_off_can_be_turned_on() {
    let (alone, _) = Alone::with_projects(&KINDS).await;
    let root = alone.new_repo("one");
    let names = ".agents/plugins.json";
    write(&root, names, r#"{"exclude":["wiki"]}"#);
    let way = root.with_file_name("way");
    assert!(link(&root, &way));
    alone.work_in(&[&root]).await;
    alone.work_in_repo(&way, &root, &key_of(&root)).await;
    let set = alone.set_in(&root, "agy", "jira", Some(false)).await;
    assert!(set.is_ok_and(|codes| codes.is_empty()));
    let text = fs::read_to_string(root.join(names)).unwrap();
    assert_eq!(text, r#"{"exclude":["wiki","jira"]}"#);
    for cwd in [&root, &way] {
        let shown = alone.view("agy", cwd).await;
        let blocked = |at: usize| shown["plugins"][at]["blocked"].clone();
        assert_eq!(shown["plugins"][0]["set"], false);
        assert_eq!((blocked(0), blocked(1)), (Value::Null, json!("excluded")));
    }
    alone.plugins.shutdown().await;
}

fn each(view: &Value, field: &str) -> Vec<(String, Value)> {
    let plugins = view["plugins"].as_array().unwrap().iter();
    let pair = |plugin: &Value| {
        let name = plugin["name"].as_str().unwrap().to_string();
        (name, plugin[field].clone())
    };
    plugins.map(pair).collect()
}

fn pairs(all: &[(&str, Value)]) -> Vec<(String, Value)> {
    let pair = |(name, value): &(&str, Value)| (name.to_string(), value.clone());
    all.iter().map(pair).collect()
}

const NAMES: [&str; 7] = [
    "absent", "both", "broken", "excluded", "fine", "other", "server",
];

async fn with_every_state() -> Alone {
    let alone = Alone::start_with(&["claude", "agy"], |_| {}).await;
    let fake = &alone.fake;
    fake.use_folders("agy");
    for name in NAMES {
        let files = [("skills/a/SKILL.md", SKILL), (".mcp.json", MCP)];
        let count = if name == "server" { 2 } else { 1 };
        alone.put_in_store("01M", name, &files[..count]);
    }
    let broken = |name: &str| Found {
        error: Some("bad".to_string()),
        ..found(name, true, true)
    };
    for kind in ["claude", "agy"] {
        fake.cannot_use(kind, "odd");
        fake.exclude(kind, &["BOTH", "excluded", "other", "server", "off"]);
        fake.put(kind, broken("both"));
        fake.put(kind, broken("broken"));
        fake.put(kind, found("excluded", true, true));
        fake.put(kind, found("fine", true, true));
        fake.put(kind, found("other", false, true));
    }
    alone
}

#[tokio::test]
async fn why_a_plugin_is_blocked() {
    let alone = with_every_state().await;
    let fake = &alone.fake;
    let work = alone.new_dir("work");
    let shown = alone.view("claude", &work).await;
    let blocked = [
        ("absent", json!("not_installed")),
        ("both", json!("excluded")),
        ("broken", json!("unreadable")),
        ("excluded", json!("excluded")),
        ("fine", Value::Null),
        ("other", json!("outside")),
        ("server", json!("cant_use")),
    ];
    assert_eq!(each(&shown, "blocked"), pairs(&blocked));
    let default = [
        ("absent", json!("off")),
        ("both", json!("on")),
        ("broken", json!("on")),
        ("excluded", json!("on")),
        ("fine", json!("on")),
        ("other", Value::Null),
        ("server", json!("off")),
    ];
    assert_eq!(each(&shown, "default"), pairs(&default));

    fake.put("claude", found("server", true, true));
    let shown = alone.view("claude", &work).await;
    let of_server = |field: &str| each(&shown, field)[6].clone();
    assert_eq!(of_server("blocked"), ("server".into(), json!("cant_use")));
    assert_eq!(of_server("default"), ("server".into(), json!("off")));

    fake.fail("claude", "list", "cannot read it");
    let shown = alone.view("claude", &work).await;
    assert_eq!(shown["agent"]["error"], "cannot read it");
    let all = |value: Value| NAMES.map(|name| (name.to_string(), value.clone()));
    assert_eq!(each(&shown, "blocked"), all(json!("unknown")));
    alone.remove_cli("claude");
    let shown = alone.view("claude", &work).await;
    assert_eq!(shown["agent"]["available"], false);
    assert!(shown["agent"]["reason"].is_string());
    assert_eq!(each(&shown, "blocked"), all(json!("unavailable")));
    assert_eq!(each(&shown, "default"), all(Value::Null));
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn why_a_plugin_is_blocked_where_folders_are_used() {
    let alone = with_every_state().await;
    let fake = &alone.fake;
    let work = alone.new_dir("work");
    alone.put_in_store("01M", "off", &[("skills/a/SKILL.md", SKILL)]);
    fake.put("agy", found("off", true, false));
    let expected = |unmade: Value| {
        pairs(&[
            ("absent", unmade.clone()),
            ("both", json!("excluded")),
            ("broken", json!("unreadable")),
            ("excluded", json!("excluded")),
            ("fine", unmade),
            ("off", json!("off_in_agent")),
            ("other", json!("outside")),
            ("server", json!("cant_use")),
        ])
    };
    let blocked = async || each(&alone.view("agy", &work).await, "blocked");
    assert_eq!(blocked().await, expected(Value::Null));
    let folders = alone.folders();
    assert_eq!(names_in(&folders.join("on")).len(), 8);
    assert_eq!(names_in(&folders), ["on"]);
    fs::remove_dir_all(folders.join("on/absent")).unwrap();
    let of_fine = "on/fine/.agents/plugins/fine/plugin.json";
    fs::remove_file(folders.join(of_fine)).unwrap();
    fake.fail("agy", "convert", "agy cannot have it");
    assert_eq!(blocked().await, expected(json!("unreadable")));
    fake.mend("agy", "convert");
    assert_eq!(blocked().await, expected(Value::Null));
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_new_agent_has_what_is_installed() {
    let alone = Alone::start_with(&["claude"], |_| {}).await;
    let id = alone.add_jira("qa").await;
    assert_eq!(alone.take(&id, "jira").await, None);
    alone.add_agent("codex").await;
    let work = alone.new_dir("work");
    let blocked = async || each(&alone.view("codex", &work).await, "blocked");
    assert_eq!(blocked().await, pairs(&[("jira", json!("not_installed"))]));
    alone.plugins.fill();
    alone.quiet().await;
    assert_eq!(blocked().await, pairs(&[("jira", Value::Null)]));
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn the_default_is_what_is_set_for_the_agent() {
    let alone = Alone::start_with(&["claude"], |_| {}).await;
    let id = alone.add_jira("qa").await;
    assert_eq!(alone.take(&id, "jira").await, None);
    let work = alone.new_dir("work");
    let default = async |after: &'static str| {
        alone.db(move |c| c.execute_batch(after)).await;
        alone.view("claude", &work).await["plugins"][0]["default"].clone()
    };
    assert_eq!(default("").await, "on");
    let off = "UPDATE plugin_settings SET is_on = 0";
    assert_eq!(default(off).await, "off");
    let left = "INSERT INTO plugin_pending (agent_id, plugin, is_on, had_ours)
                VALUES ('claude', 'JIRA', 1, 1)";
    assert_eq!(default(left).await, "on");
    let nothing = "DELETE FROM plugin_pending; DELETE FROM plugin_settings";
    assert_eq!(default(nothing).await, "on");
    alone.fake.take("claude", "jira");
    let on = "INSERT INTO plugin_settings (agent_id, plugin, is_on) VALUES ('claude', 'jira', 1)";
    assert_eq!(default(on).await, "off");
    alone.plugins.shutdown().await;
}
