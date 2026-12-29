use hub_base::clock::ManualClock;

use super::*;
use crate::store;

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
    });
    let plugins = plugins.await.unwrap();
    let update = || Task::Update {
        marketplace: "01M".into(),
        plugin: "jira".into(),
        is_far: false,
    };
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
    // Another agent is another job.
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
    // Filling leaves what failed for its user to try again.
    assert!(Task::Fill(Vec::new()).settles(&row(None)));
    assert!(!Task::Fill(Vec::new()).settles(&row(Some("no"))));
    plugins.shutdown().await;
}
