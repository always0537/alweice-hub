use std::fs;

use serde_json::Value;

use super::*;
use crate::sessions::Subscription;
use crate::sessions::live_tests::{ready_now, subscribe};
use crate::testing::alone::Alone;
use crate::variables::tests::{agent, assert_has, store};

async fn synced() -> (Alone, Subscription) {
    let alone = Alone::start().await;
    sync(&alone).await;
    let sub = subscribe(&alone.state.sessions).await;
    (alone, sub)
}

async fn sync(alone: &Alone) {
    sync_once(&alone.state).await.unwrap();
}

async fn told(sub: &mut Subscription) -> usize {
    let events = ready_now(sub).await;
    for event in &events {
        assert_eq!(event["type"], "variables.changed");
        assert_eq!(event["data"], json!({}));
        assert_eq!(event["session"], Value::Null);
    }
    events.len()
}

#[tokio::test]
async fn without_variables_no_file_is_touched() {
    let (alone, mut sub) = synced().await;
    let (_, path) = agent(&alone, "claude", "claude");
    let text = "{ \"env\":{\"MINE\" :\"1\"} }";
    fs::write(&path, text).unwrap();
    let before = fs::metadata(&path).unwrap().modified().unwrap();
    let (_, config) = agent(&alone, "codex", "codex");
    sync(&alone).await;
    assert_eq!(told(&mut sub).await, 1);
    let (other, other_path) = agent(&alone, "claude", "other");
    store(&alone, "X", Some(&other), "x");
    sync(&alone).await;
    assert_has(&other_path, &[("X", "x")]);
    assert_eq!(fs::read_to_string(&path).unwrap(), text);
    assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), before);
    assert!(!config.exists());
}

#[tokio::test]
async fn a_file_is_brought_back_in_step() {
    let (alone, _) = synced().await;
    let (_, settings) = agent(&alone, "claude", "claude");
    let (_, config) = agent(&alone, "codex", "codex");
    let json = r#"{"model": "m", "env": {"MINE": "1", "X": "old"}}"#;
    let toml = "model = \"m\"\n\n[shell_environment_policy.set]\nMINE = \"1\"\nX = \"old\"\n";
    let want = [("MINE", "1"), ("X", "new")];
    store(&alone, "X", None, "new");
    for _ in 0..2 {
        fs::write(&settings, json).unwrap();
        fs::write(&config, toml).unwrap();
        sync(&alone).await;
        assert_has(&settings, &want);
        assert_has(&config, &want);
        let text = fs::read_to_string(&settings).unwrap();
        assert_eq!(text, json.replace("old", "new"));
        let text = fs::read_to_string(&config).unwrap();
        assert_eq!(text, toml.replace("old", "new"));
    }

    fs::write(&settings, r#"{"env": {"MINE": "1"}}"#).unwrap();
    fs::remove_file(&config).unwrap();
    sync(&alone).await;
    assert_has(&settings, &want);
    assert_has(&config, &want[1..]);
}

#[tokio::test(start_paused = true)]
async fn the_files_are_brought_in_step_at_the_start_and_every_minute() {
    let (alone, _) = synced().await;
    let (_, path) = agent(&alone, "claude", "work");
    store(&alone, "X", None, "x");
    let in_step = async || {
        let start = tokio::time::Instant::now();
        while !fs::read_to_string(&path).is_ok_and(|text| text.contains("\"X\"")) {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        start.elapsed()
    };
    let syncing = Syncing::start(&alone.state, EVERY);
    assert!(in_step().await < Duration::from_secs(5));
    fs::write(&path, "{}").unwrap();
    let waited = in_step().await;
    assert!(waited > Duration::from_secs(50), "{waited:?}");
    assert!(waited < Duration::from_secs(65), "{waited:?}");
    syncing.stop().await;
}

#[tokio::test]
async fn a_folder_that_is_not_there_is_not_made() {
    let (alone, _) = synced().await;
    let default = alone.add_agent("codex", None, "default").id;
    let (picked, picked_path) = agent(&alone, "claude", "picked");
    let picked_dir = picked_path.parent().unwrap();
    fs::remove_dir(picked_dir).unwrap();
    store(&alone, "X", None, "x");
    let error = |id: &str| alone.state.variables.error_of(id);
    sync(&alone).await;
    assert_eq!(error(&picked).unwrap(), "its folder is missing");
    assert_eq!(error(&default), None);
    let dir = alone.home().join(".codex");
    assert!(!dir.exists() && !picked_dir.exists());

    fs::create_dir(&dir).unwrap();
    fs::create_dir(picked_dir).unwrap();
    sync(&alone).await;
    assert_has(&dir.join("config.toml"), &[("X", "x")]);
    assert_has(&picked_path, &[("X", "x")]);
    assert_eq!(error(&picked), None);
}

#[tokio::test]
async fn a_new_agent_gets_the_shared_values() {
    let (alone, _) = synced().await;
    store(&alone, "X", None, "x");
    sync(&alone).await;
    let (_, path) = agent(&alone, "claude", "new");
    sync(&alone).await;
    assert_has(&path, &[("X", "x")]);
}

#[tokio::test]
async fn a_sync_tells_of_what_it_changed_only() {
    let (alone, mut sub) = synced().await;
    let (id, path) = agent(&alone, "claude", "work");
    let error = || alone.state.variables.error_of(&id);
    sync(&alone).await;
    assert_eq!(told(&mut sub).await, 1);
    store(&alone, "X", None, "x");
    sync(&alone).await;
    assert_eq!(told(&mut sub).await, 1);
    assert_has(&path, &[("X", "x")]);
    for _ in 0..3 {
        fs::write(&path, "{}").unwrap();
        sync(&alone).await;
        assert_has(&path, &[("X", "x")]);
    }
    assert_eq!(told(&mut sub).await, 0);
    fs::write(&path, "{").unwrap();
    sync(&alone).await;
    assert!(error().is_some());
    assert_eq!(told(&mut sub).await, 1);
    fs::write(&path, "{}").unwrap();
    sync(&alone).await;
    assert_eq!(error(), None);
    assert_eq!(told(&mut sub).await, 1);
}
