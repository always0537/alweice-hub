use std::time::Duration;

use super::*;
use crate::store;

pub(crate) type Said = Arc<Mutex<Vec<String>>>;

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
    assert_eq!(launches.get(&m1, Kind::Session, "s").await, None);
    launches.keep(&m1, Kind::Session, "s:one").await;
    launches.keep(&m2, Kind::Session, "s:two").await;
    launches.keep(&m1, Kind::Session, "s:three").await;
    assert_eq!(
        launches.get(&m1, Kind::Session, "s").await.as_deref(),
        Some("three")
    );
    assert_eq!(
        launches.get(&m2, Kind::Session, "s").await.as_deref(),
        Some("two")
    );
    assert_eq!(launches.get(&m1, Kind::Session, "other").await, None);
}

#[tokio::test]
async fn a_launch_that_cannot_be_kept_is_logged_without_it() {
    let (dir, launches, _) = launches();
    launches
        .keep(&"gone".to_string(), Kind::Session, "s:the-secret")
        .await;
    assert_eq!(
        launches.get(&"gone".to_string(), Kind::Session, "s").await,
        None
    );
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
    launches.keep(&m1, Kind::Session, "s:one").await;
    assert_eq!(count(), 1);
    launches.keep(&m1, Kind::Session, "s:one").await;
    assert_eq!(count(), 1);
    launches.keep(&m1, Kind::Session, "s:two").await;
    launches.keep(&m1, Kind::Session, "t:three").await;
    assert_eq!(count(), 3);
    let before = launches.of_machine(&m1, Kind::Session).await;
    launches
        .settle(&m1, Kind::Session, before, &HashMap::new())
        .await;
    assert_eq!(count(), 4);
    launches
        .settle(&m1, Kind::Session, Vec::new(), &HashMap::new())
        .await;
    assert_eq!(launches.delete_machine(&m1).await, Ok(1));
    assert_eq!(count(), 4);
    assert!(said.lock().unwrap().iter().all(|k| k == "launches.changed"));
}

#[tokio::test]
async fn only_what_the_list_says_otherwise_about_goes() {
    let (_dir, launches, _) = launches();
    let m1 = "m1".to_string();
    for given in ["ours:a", "taken:b", "ended:c", "gone:d", "again:e"] {
        launches.keep(&m1, Kind::Session, given).await;
    }
    launches
        .keep(&"m2".to_string(), Kind::Session, "gone:d")
        .await;
    let before = launches.of_machine(&m1, Kind::Session).await;
    launches.keep(&m1, Kind::Session, "again:f").await;
    let owners = HashMap::from([
        ("ours".to_string(), Some(sha256_hex("a"))),
        ("taken".to_string(), Some("self".to_string())),
        ("ended".to_string(), None),
        ("again".to_string(), None),
    ]);
    launches.settle(&m1, Kind::Session, before, &owners).await;
    let mut left = launches.of_machine(&m1, Kind::Session).await;
    left.sort();
    let row = |s: &str, l: &str| (s.to_string(), l.to_string());
    assert_eq!(left, [row("again", "f"), row("ours", "a")]);
    assert_eq!(
        launches
            .of_machine(&"m2".to_string(), Kind::Session)
            .await
            .len(),
        1
    );
}

#[tokio::test(start_paused = true)]
async fn a_launch_let_go_counts_for_the_notices_for_a_minute() {
    let (_dir, launches, _) = launches();
    let (m1, m2) = ("m1".to_string(), "m2".to_string());
    for given in ["ended:a", "replaced:b"] {
        launches.keep(&m1, Kind::Session, given).await;
    }
    launches.keep(&m2, Kind::Session, "removed:c").await;
    let let_go = [
        (&m1, "ended", sha256_hex("a")),
        (&m1, "replaced", sha256_hex("b")),
        (&m2, "removed", sha256_hex("c")),
    ];
    for (machine, session, owner) in &let_go {
        assert!(launches.owns(machine, session, owner).await, "{session}");
    }

    let before = launches.of_machine(&m1, Kind::Session).await;
    launches.keep(&m1, Kind::Session, "replaced:d").await;
    let owners = HashMap::from([("replaced".to_string(), Some(sha256_hex("d")))]);
    launches.settle(&m1, Kind::Session, before, &owners).await;
    assert_eq!(launches.delete_machine(&m2).await, Ok(1));

    assert_eq!(launches.get(&m1, Kind::Session, "ended").await, None);
    assert_eq!(
        launches
            .get(&m1, Kind::Session, "replaced")
            .await
            .as_deref(),
        Some("d")
    );
    assert_eq!(launches.get(&m2, Kind::Session, "removed").await, None);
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

fn owners(all: &[(&str, &str)]) -> HashMap<String, Option<String>> {
    let owned = |(id, launch): &(&str, &str)| (id.to_string(), Some(sha256_hex(launch)));
    all.iter().map(owned).collect()
}

#[tokio::test]
async fn each_kind_is_settled_by_its_own_list() {
    let (_dir, launches, _) = launches();
    let m1 = "m1".to_string();
    launches.keep(&m1, Kind::Session, "S:s").await;
    launches.keep(&m1, Kind::Terminal, "T:t").await;
    let row = |id: &str, launch: &str| vec![(id.to_string(), launch.to_string())];
    let (sessions, terminals) = (row("S", "s"), row("T", "t"));

    for (kind, own) in [
        (Kind::Session, owners(&[("S", "s")])),
        (Kind::Terminal, owners(&[("T", "t")])),
    ] {
        let before = launches.of_machine(&m1, kind).await;
        launches.settle(&m1, kind, before, &own).await;
        assert_eq!(launches.of_machine(&m1, Kind::Session).await, sessions);
        assert_eq!(launches.of_machine(&m1, Kind::Terminal).await, terminals);
    }
    let both = launches.owners().await.unwrap();
    assert_eq!(both.len(), 2);

    let before = launches.of_machine(&m1, Kind::Session).await;
    let none = HashMap::new();
    launches.settle(&m1, Kind::Session, before, &none).await;
    assert!(launches.of_machine(&m1, Kind::Session).await.is_empty());
    assert_eq!(launches.of_machine(&m1, Kind::Terminal).await, terminals);
}

#[tokio::test]
async fn a_terminal_gives_no_notices() {
    let (_dir, launches, _) = launches();
    let (m1, m2) = ("m1".to_string(), "m2".to_string());
    launches.keep(&m1, Kind::Terminal, "T:t").await;
    assert_eq!(launches.get(&m1, Kind::Session, "T").await, None);
    assert!(!launches.owns(&m1, "T", &sha256_hex("t")).await);
    launches.keep(&m1, Kind::Terminal, "T:u").await;
    assert!(!launches.owns(&m1, "T", &sha256_hex("t")).await);
    let before = launches.of_machine(&m1, Kind::Terminal).await;
    let none = HashMap::new();
    launches.settle(&m1, Kind::Terminal, before, &none).await;
    assert!(!launches.owns(&m1, "T", &sha256_hex("u")).await);
    launches.keep(&m2, Kind::Terminal, "T:t").await;
    assert_eq!(launches.delete_machine(&m2).await, Ok(1));
    assert!(!launches.owns(&m2, "T", &sha256_hex("t")).await);
}

#[test]
fn the_path_tells_the_kind() {
    for path in [
        "/api/terminals",
        "/api/terminals?x=1",
        "/api/terminals/T/start",
    ] {
        assert_eq!(Kind::of_path(path), Kind::Terminal, "{path}");
    }
    for path in ["/api/sessions", "/api/sessions/S/resume", "/api/terminalsx"] {
        assert_eq!(Kind::of_path(path), Kind::Session, "{path}");
    }
}

#[tokio::test]
async fn a_terminal_taken_over_there_is_forgotten() {
    let (_dir, launches, said) = launches();
    let m1 = "m1".to_string();
    launches.keep(&m1, Kind::Session, "S:s").await;
    for given in ["taken:a", "gone:b", "ours:c"] {
        launches.keep(&m1, Kind::Terminal, given).await;
    }
    said.lock().unwrap().clear();

    let before = launches.of_machine(&m1, Kind::Terminal).await;
    let listed = owners(&[("taken", "another"), ("ours", "c")]);
    launches.settle(&m1, Kind::Terminal, before, &listed).await;

    let left = |id: &str, launch: &str| vec![(id.to_string(), launch.to_string())];
    let terminals = launches.of_machine(&m1, Kind::Terminal).await;
    assert_eq!(terminals, left("ours", "c"));
    let sessions = launches.of_machine(&m1, Kind::Session).await;
    assert_eq!(sessions, left("S", "s"));
    assert_eq!(*said.lock().unwrap(), ["launches.changed"]);
}

#[tokio::test]
async fn a_launch_is_still_there_after_a_restart() {
    let (dir, launches, _) = launches();
    let m1 = "m1".to_string();
    launches.keep(&m1, Kind::Session, "s:one").await;
    drop(launches);
    let db = Db::new(store::open(dir.path()).unwrap());
    let again = Launches::new(db, Log::new(dir.path()), Arc::new(|_, _| {}));
    assert_eq!(
        again.get(&m1, Kind::Session, "s").await.as_deref(),
        Some("one")
    );
}
