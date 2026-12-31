use hub_base::clock::ManualClock;

use super::*;
use crate::alone::{Alone, MARKET, update};
use crate::store;
use crate::testing::{own, write};

#[tokio::test]
async fn no_update_or_move_while_its_marketplace_is_removed() {
    let dir = tempfile::tempdir().unwrap();
    let plugins = Plugins::start(Settings {
        data_dir: dir.path().to_path_buf(),
        agent_env: None,
        kinds: Kinds::new(hub_agent::adapters::ALL),
        drivers: None,
        db: Db::new(store::open(dir.path()).unwrap()),
        clock: Arc::new(ManualClock::new(1_800_000_000)),
        log: Log::new(dir.path()),
        git: None,
        limit: LIMIT,
        settle_limit: SETTLE_LIMIT,
        sync: SYNC,
        keep: KEEP,
        auto: false,
        publish: Arc::new(|_, _| {}),
        notices: tokio::sync::mpsc::unbounded_channel().0,
    });
    let plugins = plugins.await.unwrap();
    let update = || update("jira", false);
    let to_move = |agents: &[&str]| Task::Move {
        marketplace: "01M".into(),
        plugin: "jira".into(),
        agents: agents.iter().map(|id| id.to_string()).collect(),
        project: None,
        is_far: false,
    };
    let removing = Removing::new(&plugins.0, "01M".into());
    assert_eq!(plugins.enqueue(update()), Err(Refused::NotFound));
    assert_eq!(plugins.enqueue(to_move(&["a"])), Err(Refused::NotFound));
    assert!(plugins.progress().jobs.is_empty());
    drop(removing);
    assert!(plugins.enqueue(update()).is_ok());
    let first = plugins.enqueue(to_move(&["a"])).unwrap();
    assert_ne!(plugins.enqueue(to_move(&["a", "b"])).unwrap(), first);
    assert_eq!(plugins.enqueue(to_move(&["a"])).unwrap(), first);
    let row = |error: Option<&str>| Pending {
        agent: "a".into(),
        plugin: "JIRA".into(),
        is_on: false,
        own: None,
        had_ours: false,
        error: error.map(str::to_string),
    };
    assert!(to_move(&["a"]).settles(&row(Some("no"))));
    assert!(Task::Fill(Vec::new()).settles(&row(None)));
    assert!(!Task::Fill(Vec::new()).settles(&row(Some("no"))));
    plugins.shutdown().await;
}

#[tokio::test]
async fn turned_off_while_it_waits() {
    let alone = Alone::start(&["claude"]).await;
    let both = |text| [("jira", text), ("wiki", text)];
    alone.offer("c1", &both("1")).await;
    alone.install("jira").await;
    alone.install("wiki").await;
    alone.offer("c2", &both("2")).await;
    let busy = alone.busy("jira").await;
    for name in ["jira", "wiki"] {
        alone.plugins.enqueue(update(name, true)).unwrap();
    }
    let off = alone.plugins.set_plugin_auto("jira".into(), false);
    off.await.unwrap();
    busy.add_permits(1);
    alone.settled().await;
    assert_eq!([alone.in_store("jira"), alone.in_store("wiki")], ["1", "2"]);
    assert!(alone.plugins.progress().jobs.is_empty());

    alone.plugins.enqueue(update("jira", false)).unwrap();
    alone.settled().await;
    assert_eq!(alone.in_store("jira"), "2");
    alone.plugins.shutdown().await;
}

#[tokio::test]
async fn the_hubs_own_job_keeps_why_a_move_failed() {
    let alone = Alone::start(&["claude", "codex"]).await;
    alone.offer("c1", &[("jira", "1")]).await;
    alone.install("jira").await;
    let (plugins, fake) = (&alone.plugins, &alone.fake);
    let to_move = || Task::Move {
        marketplace: MARKET.into(),
        plugin: "jira".into(),
        agents: vec!["codex".into()],
        project: None,
        is_far: false,
    };
    let settle = |is_auto| Task::Settle {
        marketplace: MARKET.into(),
        plugin: "jira".into(),
        agent: "codex".into(),
        is_auto,
    };
    let failed = || -> Vec<String> {
        let jobs = json!(plugins.progress().jobs);
        let failed = jobs.as_array().unwrap().iter();
        let failed = failed.filter(|job| job["state"] == "failed");
        failed
            .map(|job| job["kind"].as_str().unwrap().to_string())
            .collect()
    };
    let run = async |task| {
        plugins.enqueue(task).unwrap();
        alone.settled().await;
    };
    let fail_to_move = async || {
        if fake.plugins("codex").iter().all(|plugin| plugin.ours) {
            fake.put("codex", own("jira", Some("qa"), "0.5.0", true));
        }
        fake.fail("codex", "remove_own", "no");
        run(to_move()).await;
        assert_eq!(failed(), ["move"]);
        fake.mend("codex", "remove_own");
    };
    for task in [update("jira", true), settle(true)] {
        fail_to_move().await;
        run(task).await;
        assert_eq!(failed(), ["move"]);
    }
    for task in [update("jira", false), settle(false)] {
        fail_to_move().await;
        run(task).await;
        assert!(failed().is_empty());
    }

    fail_to_move().await;
    let off = Task::Switch {
        marketplace: MARKET.into(),
        plugin: "jira".into(),
        agent: "claude".into(),
        on: false,
    };
    fake.fail("claude", "turn_off", "no");
    run(off).await;
    assert_eq!(failed(), ["move", "turn_off"]);
    run(update("jira", true)).await;
    assert_eq!(failed(), ["move"]);

    let busy = alone.busy("jira").await;
    let id = plugins.enqueue(update("jira", true)).unwrap();
    assert_eq!(failed(), ["move"]);
    assert_eq!(plugins.enqueue(update("jira", false)).unwrap(), id);
    assert!(failed().is_empty());
    fake.mend("claude", "turn_off");
    busy.add_permits(9);
    alone.settled().await;
    plugins.shutdown().await;
}

#[tokio::test]
async fn a_start_cleans_up() {
    let mut alone = Alone::start(&["claude"]).await;
    alone.offer("c1", &[("jira", "1"), ("wiki", "1")]).await;
    alone.install("jira").await;
    alone.install("wiki").await;
    let inner = alone.inner();
    let (kept, work, markets) = (inner.store(), inner.work(), inner.marketplaces());
    let index = kept.join(".claude-plugin").join("marketplace.json");
    let whole = fs::read(&index).unwrap();
    alone.plugins.shutdown().await;
    fs::rename(kept.join("plugins/jira"), kept.join(".old-jira")).unwrap();
    write(&kept, ".old-wiki/skills/a/SKILL.md", "old");
    write(&kept, ".tmp-1/x", "");
    write(&work, "01OLD/new/x", "");
    write(&markets, "01NOROW/x", "");
    fs::remove_file(&index).unwrap();

    alone.restart().await;
    alone.settled().await;
    assert_eq!([alone.in_store("jira"), alone.in_store("wiki")], ["1", "1"]);
    assert_eq!(fs::read(&index).unwrap(), whole);
    let left = |folder: &Path| fs::read_dir(folder).map_or(0, Iterator::count);
    assert_eq!([left(&kept), left(&work), left(&markets)], [2, 0, 1]);
    assert!(markets.join(MARKET).is_dir());
    alone.plugins.shutdown().await;
}
