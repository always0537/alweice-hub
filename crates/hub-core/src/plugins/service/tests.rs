use super::*;
use crate::clock::ManualClock;

#[tokio::test]
async fn no_update_while_its_marketplace_is_removed() {
    let dir = tempfile::tempdir().unwrap();
    let plugins = Plugins::start(Settings {
        data_dir: dir.path().to_path_buf(),
        agent_env: None,
        drivers: None,
        db: Db::new(store::open(dir.path()).unwrap()),
        clock: Arc::new(ManualClock::new(1_800_000_000)),
        log: Log::new(dir.path()),
        git: None,
        limit: LIMIT,
        settle_limit: SETTLE_LIMIT,
        keep: KEEP,
        publish: Arc::new(|_, _| {}),
    });
    let plugins = plugins.await.unwrap();
    let update = || Task::Update {
        marketplace: "01M".into(),
        plugin: "jira".into(),
        is_far: false,
    };
    let removing = Removing::new(&plugins.0, "01M".into());
    assert_eq!(plugins.enqueue(update()), Err(Refused::NotFound));
    assert!(plugins.progress().jobs.is_empty());
    drop(removing);
    assert!(plugins.enqueue(update()).is_ok());
    plugins.shutdown().await;
}
