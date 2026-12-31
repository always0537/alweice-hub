use std::fs;
use std::path::{Path, PathBuf};

use hub_agent_base::plugins::MARKER_FILE;
use hub_base::testing::files_under;
use serde_json::{Value, json};

use crate::alone::Alone;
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
