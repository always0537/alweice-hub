use std::fs;
use std::path::{Path, PathBuf};

use hub_agent_base::plugins::MARKER_FILE;
use hub_base::testing::files_under;
use serde_json::{Value, json};

use crate::alone::Alone;
use crate::alone::projects::key_of;
use crate::testing::{SKILL, failures, names_in, offering, write};

const KINDS: [&str; 3] = ["claude", "codex", "agy"];

#[tokio::test]
async fn the_folders_are_updated_too() {
    let alone = Alone::with_installed(KINDS).await;
    assert_eq!(alone.switch("jira", "c", false).await, None);
    assert_eq!(alone.copy("agy"), None);
    alone.offer_version(2, &[]).await;
    let before = alone.changes().len();
    assert_eq!(alone.update().await, None);
    assert!(alone.has_new_folder());
    assert_eq!(alone.copy("agy"), None);
    let mut changes = alone.changes().split_off(before);
    changes.retain(|call| call.starts_with("agy "));
    assert_eq!(changes, ["agy convert jira"]);

    assert_eq!(alone.switch("jira", "c", true).await, None);
    alone.offer_version(3, &[]).await;
    assert!(alone.has_new_folder());
    assert_eq!(alone.update().await, None);
    assert_eq!(alone.in_store("jira"), "3");
    assert!(alone.has_new_folder());
    assert_eq!(alone.copy("agy"), Some((true, true)));

    alone.offer_version(4, &[]).await;
    alone.fake.fail("agy", "convert", "agy cannot have it");
    let failed = failures(alone.update().await);
    assert_eq!(failed, json!([["c", "agy cannot have it"]]));
    let left = "c jira true - true agy cannot have it";
    assert_eq!(alone.left().await, [left]);
    assert_eq!(alone.copy("codex"), Some((true, true)));
    alone.plugins.shutdown().await;
}

const JIRA: (&str, &str) = ("jira/skills/a/SKILL.md", SKILL);
const JENKINS: (&str, &str) = ("jenkins/skills/a/SKILL.md", SKILL);

async fn with_folders() -> Alone {
    let alone = Alone::with_ids(&["agy"]).await;
    alone.fake.use_folders("agy");
    let offered = offering("qa", &["jira", "jenkins"]);
    let id = alone.add("qa", &offered, &[JIRA, JENKINS]).await;
    for name in ["jira", "jenkins"] {
        assert_eq!(alone.take(&id, name).await, None, "{name}");
    }
    alone
}

fn plugin_on(alone: &Alone, name: &str) -> PathBuf {
    let on = alone.folders().join("on").join(name);
    on.join(".agents/plugins").join(name)
}

fn contents(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let read = |file: PathBuf| {
        let rel = file.strip_prefix(dir).unwrap().to_path_buf();
        (rel, fs::read(&file).unwrap())
    };
    let mut files: Vec<_> = files_under(dir).into_iter().map(read).collect();
    files.sort();
    files
}

fn assert_ready(alone: &Alone, name: &str) {
    let packed = contents(&alone.inner().store().join("plugins").join(name));
    assert!(!packed.is_empty());
    let mut on = contents(&plugin_on(alone, name));
    let converted = Path::new("plugin.json");
    assert!(on.iter().any(|(rel, _)| rel == converted), "{name}");
    on.retain(|(rel, _)| rel != converted);
    assert_eq!(on, packed, "{name}");
    let off = contents(&alone.folders().join("off").join(name));
    assert_eq!(off.len(), 1, "{name}");
    assert_eq!(off[0].0, Path::new(".agents/plugins.json"));
    let off: Value = serde_json::from_slice(&off[0].1).unwrap();
    assert_eq!(off, json!({ "exclude": [name] }));
}

fn folders_in(alone: &Alone, rel: &str) -> Vec<String> {
    names_in(&alone.folders().join(rel))
}

#[tokio::test]
async fn folders_are_ready_after_an_install() {
    let alone = with_folders().await;
    let names = ["jira", "jenkins"];
    for name in names {
        assert_ready(&alone, name);
    }
    let expected = names.map(|name| plugin_on(&alone, name));
    assert_eq!(alone.fake.converted(), expected);
    assert_eq!(folders_in(&alone, ""), ["off", "on"]);
    alone.plugins.shutdown().await;

    let alone = Alone::with_ids(&["claude"]).await;
    alone.fake.use_folders("agy");
    let id = alone.add_jira("qa").await;
    assert_eq!(alone.take(&id, "jira").await, None);
    assert!(folders_in(&alone, "").is_empty());
    assert!(alone.fake.converted().is_empty());
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn an_install_outlives_a_failed_conversion() {
    let alone = Alone::with_ids(&["agy"]).await;
    alone.fake.use_folders("agy");
    alone.fake.fail("agy", "convert", "agy cannot have it");
    let id = alone.add_jira("qa").await;
    assert_eq!(alone.take(&id, "jira").await, None);
    assert_eq!(alone.stored(), ["jira"]);
    assert!(folders_in(&alone, "on").is_empty());
    assert_eq!(folders_in(&alone, ""), ["off", "on"]);
    assert_eq!(folders_in(&alone, "off"), ["jira"]);
    let log = alone.log();
    assert!(log.contains("agy cannot have it"), "{log}");
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn a_restart_puts_the_folders_right() {
    let mut alone = with_folders().await;
    alone.restart().await;
    assert_eq!(alone.fake.converted().len(), 2);

    let folders = alone.folders();
    for gone in ["on/jira", "off/jira"] {
        fs::remove_dir_all(folders.join(gone)).unwrap();
    }
    for more in ["on/old/x", "off/old/x", ".tmp-1/x"] {
        fs::create_dir_all(folders.join(more)).unwrap();
    }
    let jenkins = plugin_on(&alone, "jenkins");
    let marker = fs::read_to_string(jenkins.join(MARKER_FILE)).unwrap();
    assert!(marker.contains("2027-01-15"));
    let older = marker.replace("2027-01-15", "2026-01-15");
    write(&jenkins, MARKER_FILE, &older);
    write(&jenkins, "skills/a/SKILL.md", "old");
    alone.restart().await;
    for name in ["jira", "jenkins"] {
        assert_ready(&alone, name);
    }
    assert_eq!(folders_in(&alone, ""), ["off", "on"]);
    for kind in ["on", "off"] {
        assert_eq!(folders_in(&alone, kind), ["jenkins", "jira"]);
    }
    assert_eq!(alone.fake.converted().len(), 4);
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn folders_go_with_the_plugin() {
    let alone = with_folders().await;
    alone.fake.fail("agy", "remove", "agy said no");
    assert!(alone.uninstall("jira").await.is_some());
    assert_ready(&alone, "jira");

    alone.fake.mend("agy", "remove");
    assert_eq!(alone.uninstall("jira").await, None);
    for kind in ["on", "off"] {
        assert_eq!(folders_in(&alone, kind), ["jenkins"]);
    }
    assert_eq!(folders_in(&alone, ""), ["off", "on"]);
    alone.plugins.shutdown().await;
}

fn make_old(alone: &Alone, name: &str) {
    let folder = plugin_on(alone, name);
    let marker = fs::read_to_string(folder.join(MARKER_FILE)).unwrap();
    assert!(marker.contains("2027-01-15"));
    let older = marker.replace("2027-01-15", "2026-01-15");
    write(&folder, MARKER_FILE, &older);
    write(&folder, "skills/a/SKILL.md", "old");
}

async fn why_jira_is_blocked(alone: &Alone, cwd: &Path) -> Value {
    let shown = alone.view("a", cwd).await;
    assert_eq!(shown["plugins"][1]["name"], "jira");
    shown["plugins"][1]["blocked"].clone()
}

async fn turn_jira_on(alone: &Alone, cwd: &Path) {
    let set = alone.set_at("a", cwd, "jira", Some(true)).await;
    assert!(set.is_ok_and(|set| set == [("jira".to_string(), true)].into()));
}

#[tokio::test]
async fn an_old_folder_is_made_again() {
    let alone = with_folders().await;
    let work = alone.new_dir("work");
    let made = alone.fake.converted().len();
    make_old(&alone, "jira");
    why_jira_is_blocked(&alone, &work).await;
    assert_ready(&alone, "jira");
    make_old(&alone, "jira");
    turn_jira_on(&alone, &work).await;
    assert_ready(&alone, "jira");
    why_jira_is_blocked(&alone, &work).await;
    turn_jira_on(&alone, &work).await;
    assert_eq!(alone.fake.converted().len(), made + 2);

    make_old(&alone, "jira");
    alone.fake.fail("agy", "convert", "agy cannot have it");
    assert_eq!(why_jira_is_blocked(&alone, &work).await, Value::Null);
    turn_jira_on(&alone, &work).await;
    alone.plugins.shutdown().await;
}

/// Only Windows keeps a folder where it is while a file in it is open.
#[cfg(windows)]
#[tokio::test]
async fn a_folder_in_use_is_replaced_later() {
    let alone = with_folders().await;
    let work = alone.new_dir("work");
    make_old(&alone, "jira");
    let skill = plugin_on(&alone, "jira").join("skills/a/SKILL.md");
    let open = fs::File::open(&skill).unwrap();
    assert_eq!(why_jira_is_blocked(&alone, &work).await, Value::Null);
    turn_jira_on(&alone, &work).await;
    let on = format!("agy {} jira 1", key_of(&work));
    assert_eq!(alone.switched_in_projects().await, [on]);
    assert_eq!(fs::read_to_string(&skill).unwrap(), "old");
    let log = alone.log();
    assert!(log.contains("cannot make the folder of jira"), "{log}");
    drop(open);
    why_jira_is_blocked(&alone, &work).await;
    assert_ready(&alone, "jira");
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn the_off_folder_is_checked_before_a_start() {
    let alone = with_folders().await;
    alone.add_agent("claude").await;
    let work = alone.new_dir("work");
    for kind in ["agy", "claude"] {
        alone
            .switch_in_project(kind, &key_of(&work), "jira", false)
            .await;
    }
    let given = async |agent: &str| {
        let given = alone.projects.for_launch(agent, &work).await?;
        Ok::<_, String>(json!(given.unwrap().switches))
    };
    let off = Ok(json!({ "jira": false }));
    let folder = alone.folders().join("off/jira");
    let file = folder.join(".agents/plugins.json");
    let missing = || fs::remove_dir_all(&folder).unwrap();
    let of_another = || fs::write(&file, r#"{"exclude":["jirb"]}"#).unwrap();
    let a_folder = || {
        fs::remove_file(&file).unwrap();
        fs::create_dir_all(file.join("x")).unwrap();
    };
    for spoil in [&missing as &dyn Fn(), &of_another, &a_folder] {
        spoil();
        assert_eq!(given("a").await, off);
        assert_ready(&alone, "jira");
    }

    fs::remove_dir_all(alone.folders().join("off")).unwrap();
    fs::write(alone.folders().join("off"), "x").unwrap();
    assert!(given("a").await.is_err());
    assert_eq!(given("claude").await, off);
    let on = "UPDATE project_switches SET is_on = 1";
    alone.db(|c| c.execute(on, [])).await;
    assert_eq!(given("a").await, Ok(json!({ "jira": true })));
    alone.plugins.shutdown().await;
}
