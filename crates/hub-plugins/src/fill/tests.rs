use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use hub_agent::adapters;
use hub_agent_base::plugins::{MARKER_FILE, Unsupported};
use hub_agent_base::{AgentEnv, Kinds};
use hub_base::Db;
use hub_base::clock::ManualClock;
use hub_base::log::Log;
use hub_platform::testing::write_fake_cli;
use serde_json::json;

use super::*;
use crate::service::{KEEP, LIMIT, PluginDrivers, SETTLE_LIMIT, SYNC, Settings};
use crate::store;

fn put_in_store(inner: &Inner, plugin: &str) {
    let dir = inner.store().join("plugins").join(plugin);
    std::fs::create_dir_all(dir.join("skills/a")).unwrap();
    std::fs::write(dir.join("skills/a/SKILL.md"), "---\nname: a\n---\n").unwrap();
    let marker = json!({
        "plugin": plugin, "marketplace": "01M", "marketplaceName": "qa", "commit": "c",
        "packedAt": "2026-12-26T00:00:00Z", "hub": "01H",
    });
    std::fs::write(dir.join(MARKER_FILE), marker.to_string()).unwrap();
}

/// `asked` counts how often a driver was needed, which is to ask an agent.
async fn start(dir: &Path, asked: &Arc<AtomicUsize>) -> Plugins {
    let (home, bin) = (dir.join("home"), dir.join("bin"));
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::create_dir_all(&bin).unwrap();
    write_fake_cli(&bin, "claude", "1.0.0").unwrap();
    let asked = asked.clone();
    let plugins = Plugins::start(Settings {
        data_dir: dir.to_path_buf(),
        agent_env: Some(AgentEnv {
            home,
            search_path: Some(bin.into_os_string()),
        }),
        kinds: Kinds::new(adapters::ALL),
        drivers: Some(PluginDrivers(Arc::new(move |_: &str| {
            asked.fetch_add(1, Ordering::SeqCst);
            Arc::new(Unsupported)
        }))),
        db: Db::new(store::open(dir).unwrap()),
        clock: Arc::new(ManualClock::new(1_800_000_000)),
        log: Log::new(dir),
        git: None,
        limit: LIMIT,
        settle_limit: SETTLE_LIMIT,
        sync: SYNC,
        keep: KEEP,
        auto: false,
        publish: Arc::new(|_, _| {}),
        notices: tokio::sync::mpsc::unbounded_channel().0,
    });
    plugins.await.unwrap()
}

#[tokio::test]
async fn nobody_is_asked_without_a_plugin_or_an_agent() {
    let dir = tempfile::tempdir().unwrap();
    let asked = Arc::new(AtomicUsize::new(0));
    let plugins = start(dir.path(), &asked).await;
    let inner = &plugins.0;
    let add = "INSERT INTO agents (id, kind, dir_key, name, name_key)
               VALUES ('a', 'claude', '', 'A', 'a')";
    let run = |sql: &'static str| inner.settings.db.call(move |c| c.execute(sql, []));

    run(add).await.unwrap();
    assert!(unlike(inner, Look::All).await.unwrap().is_empty());
    assert_eq!(asked.load(Ordering::SeqCst), 0);

    run("DELETE FROM agents").await.unwrap();
    put_in_store(inner, "jira");
    assert!(unlike(inner, Look::All).await.unwrap().is_empty());
    assert_eq!(asked.load(Ordering::SeqCst), 0);

    // With both it is.
    run(add).await.unwrap();
    assert!(unlike(inner, Look::All).await.unwrap().is_empty());
    assert!(asked.load(Ordering::SeqCst) > 0);
    plugins.shutdown().await;
}
