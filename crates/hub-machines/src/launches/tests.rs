use std::time::Duration;

use super::*;
use crate::store;

pub(crate) type Said = Arc<Mutex<Vec<String>>>;

/// Launches over a database with the machines `m1` and `m2`.
pub(crate) fn launches() -> (tempfile::TempDir, Launches, Said) {
    let dir = tempfile::tempdir().unwrap();
    let conn = store::open(dir.path()).unwrap();
    conn.execute_batch(
        "INSERT INTO machines (id, name, target, host_key_alias, dedupe_key, os, created_at)
         VALUES ('m1', 'one', 'one', 'a1', 'd1', 'linux', 1),
                ('m2', 'two', 'two', 'a2', 'd2', 'linux', 2);",
    )
    .unwrap();
    let log = Log::new(dir.path());
    let said = Said::default();
    let events = said.clone();
    let publish: Publish = Arc::new(move |kind: &str, data| {
        assert_eq!(data, json!({}));
        events.lock().unwrap().push(kind.to_string());
    });
    (dir, Launches::new(Db::new(conn), log, publish), said)
}

#[tokio::test]
async fn the_newest_launch_of_each_session_is_kept() {
    let (_dir, launches, _) = launches();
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
    let (dir, launches, _) = launches();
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
    let (_dir, launches, _) = launches();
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

#[tokio::test]
async fn a_change_is_said_once_and_nothing_changed_is_not() {
    let (_dir, launches, said) = launches();
    let m1 = "m1".to_string();
    let count = || said.lock().unwrap().len();
    launches.keep(&m1, "s:one").await;
    assert_eq!(count(), 1);
    launches.keep(&m1, "s:one").await;
    assert_eq!(count(), 1);
    launches.keep(&m1, "s:two").await;
    launches.keep(&m1, "t:three").await;
    assert_eq!(count(), 3);
    // Both go at once.
    let before = launches.of_machine(&m1).await;
    launches.settle(&m1, before, &HashMap::new()).await;
    assert_eq!(count(), 4);
    launches.settle(&m1, Vec::new(), &HashMap::new()).await;
    assert_eq!(launches.delete_machine(&m1).await, Ok(1));
    assert_eq!(count(), 4);
    assert!(said.lock().unwrap().iter().all(|k| k == "launches.changed"));
}

#[tokio::test]
async fn only_what_the_list_says_otherwise_about_goes() {
    let (_dir, launches, _) = launches();
    let m1 = "m1".to_string();
    for given in ["ours:a", "taken:b", "ended:c", "gone:d", "again:e"] {
        launches.keep(&m1, given).await;
    }
    launches.keep(&"m2".to_string(), "gone:d").await;
    let before = launches.of_machine(&m1).await;
    launches.keep(&m1, "again:f").await;
    let owners = HashMap::from([
        ("ours".to_string(), Some(sha256_hex("a"))),
        ("taken".to_string(), Some("self".to_string())),
        ("ended".to_string(), None),
        ("again".to_string(), None),
    ]);
    launches.settle(&m1, before, &owners).await;
    let mut left = launches.of_machine(&m1).await;
    left.sort();
    let row = |s: &str, l: &str| (s.to_string(), l.to_string());
    assert_eq!(left, [row("again", "f"), row("ours", "a")]);
    assert_eq!(launches.of_machine(&"m2".to_string()).await.len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_launch_let_go_counts_for_the_notices_for_a_minute() {
    let (_dir, launches, _) = launches();
    let (m1, m2) = ("m1".to_string(), "m2".to_string());
    for given in ["ended:a", "replaced:b"] {
        launches.keep(&m1, given).await;
    }
    launches.keep(&m2, "removed:c").await;
    let let_go = [
        (&m1, "ended", sha256_hex("a")),
        (&m1, "replaced", sha256_hex("b")),
        (&m2, "removed", sha256_hex("c")),
    ];
    for (machine, session, owner) in &let_go {
        assert!(launches.owns(machine, session, owner).await, "{session}");
    }

    let before = launches.of_machine(&m1).await;
    launches.keep(&m1, "replaced:d").await;
    let owners = HashMap::from([("replaced".to_string(), Some(sha256_hex("d")))]);
    launches.settle(&m1, before, &owners).await;
    assert_eq!(launches.delete_machine(&m2).await, Ok(1));

    // Nothing is asked of a session with them, and the browsers are not told of them.
    assert_eq!(launches.get(&m1, "ended").await, None);
    assert_eq!(launches.get(&m1, "replaced").await.as_deref(), Some("d"));
    assert_eq!(launches.get(&m2, "removed").await, None);
    assert_eq!(launches.owners().await, Ok(vec![sha256_hex("d")]));

    tokio::time::advance(LET_GO_FOR - Duration::from_secs(1)).await;
    for (machine, session, owner) in &let_go {
        assert!(launches.owns(machine, session, owner).await, "{session}");
    }
    assert!(!launches.owns(&m2, "ended", &sha256_hex("a")).await);
    assert!(!launches.owns(&m1, "other", &sha256_hex("a")).await);

    tokio::time::advance(Duration::from_secs(1)).await;
    for (machine, session, owner) in &let_go {
        assert!(!launches.owns(machine, session, owner).await, "{session}");
    }
    assert!(launches.owns(&m1, "replaced", &sha256_hex("d")).await);
}
