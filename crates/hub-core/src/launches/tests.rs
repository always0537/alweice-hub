use std::time::Duration;

use super::*;
use crate::store;

/// Launches over a database with the machines `m1` and `m2`.
fn launches() -> (tempfile::TempDir, Launches) {
    let dir = tempfile::tempdir().unwrap();
    let conn = store::open(dir.path()).unwrap();
    conn.execute_batch(
        "INSERT INTO machines (id, name, target, host_key_alias, dedupe_key, os, created_at)
         VALUES ('m1', 'one', 'one', 'a1', 'd1', 'linux', 1),
                ('m2', 'two', 'two', 'a2', 'd2', 'linux', 2);",
    )
    .unwrap();
    let log = Log::new(dir.path());
    (dir, Launches::new(Db::new(conn), log))
}

#[tokio::test]
async fn the_newest_launch_of_each_session_is_kept() {
    let (_dir, launches) = launches();
    let (m1, m2) = ("m1".to_string(), "m2".to_string());
    assert_eq!(launches.get(&m1, "s").await, None);
    launches.keep(&m1, "s:one").await;
    launches.keep(&m2, "s:two").await;
    launches.keep(&m1, "s:three").await;
    assert_eq!(launches.get(&m1, "s").await.as_deref(), Some("three"));
    assert_eq!(launches.get(&m2, "s").await.as_deref(), Some("two"));
    assert_eq!(launches.get(&m1, "other").await, None);
}

#[tokio::test]
async fn a_launch_that_cannot_be_kept_is_logged_without_it() {
    let (dir, launches) = launches();
    launches.keep(&"gone".to_string(), "s:the-secret").await;
    assert_eq!(launches.get(&"gone".to_string(), "s").await, None);
    let log = std::fs::read_to_string(Log::new(dir.path()).path()).unwrap();
    assert!(
        log.contains("Couldn't keep the launch of a session"),
        "{log}"
    );
    assert!(!log.contains("the-secret"), "{log}");
}

#[tokio::test(start_paused = true)]
async fn turns_are_one_at_a_time_for_each_session() {
    let (_dir, launches) = launches();
    let m1 = "m1".to_string();
    let soon = Duration::from_secs(1);
    let first = launches.turn(&m1, "s").await;
    let other = tokio::time::timeout(soon, launches.turn(&m1, "t")).await;
    assert!(other.is_ok());
    let second = tokio::time::timeout(soon, launches.turn(&m1, "s")).await;
    assert!(second.is_err());
    drop(first);
    let second = tokio::time::timeout(soon, launches.turn(&m1, "s")).await;
    assert!(second.is_ok());
}
