use super::*;
use crate::alone::Alone;
use crate::auto;

/// Has the plugins looked at, and waits until everything that comes of it is over.
async fn look(alone: &Alone) {
    auto::look(alone.inner(), &mut alone.inner().lock(), Found::default());
    let is_idle = || alone.inner().lock().auto.is_idle();
    alone.until("the end of the look", is_idle).await;
}

#[tokio::test]
async fn nobody_listens() {
    let alone = Alone::start(&["claude"]).await;
    let owed = async || {
        let db = &alone.inner().settings.db;
        db.call(|c| owed(c, "jira")).await.unwrap()
    };
    alone.offer("c1", &[("jira", "1")]).await;
    alone.install("jira").await;
    alone.fake.keep_copies("claude");
    alone.fake.fail("claude", "install_copy", "no");
    alone.offer("c2", &[("jira", "2")]).await;
    assert!(alone.inner().settings.notices.is_closed());
    look(&alone).await;
    assert!(owed().await.is_some());
    alone.fake.mend("claude", "install_copy");
    look(&alone).await;
    assert_eq!(owed().await, None);
    let log = alone.log();
    assert!(log.contains("INFO"), "{log}");
    assert!(!log.contains("ERROR"), "{log}");
    alone.plugins.shutdown().await;
}
