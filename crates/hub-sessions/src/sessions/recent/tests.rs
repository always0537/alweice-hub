use std::path::Path;

use rusqlite::Connection;
use serde_json::json;

use crate::sessions::SessionError;
use crate::sessions::db::{self, NewSession};
use crate::sessions::live::tests::{live, subscribe, until_ended};
use crate::sessions::recent;
use crate::sessions::tests::{Fixture, S1, S2, S3, START};

fn folder(fx: &Fixture, name: &str) -> String {
    let path = fx.work.join(name);
    std::fs::create_dir_all(&path).unwrap();
    path.to_string_lossy().into_owned()
}

fn insert(
    conn: &mut Connection,
    agent_id: &str,
    agent_session_id: &str,
    cwd: &str,
) -> Result<(), SessionError> {
    let new = NewSession {
        id: ulid::Ulid::new().to_string(),
        agent_id: agent_id.to_string(),
        agent_session_id: agent_session_id.to_string(),
        cwd: cwd.to_string(),
        title: String::new(),
        title_by_user: false,
        updated_at: START,
        lead: None,
        schedule: None,
    };
    db::insert(conn, &new).map(|_| ())
}

fn list(conn: &Connection, agent_id: &str) -> Vec<String> {
    recent::list(conn, agent_id).unwrap()
}

fn rows_of(conn: &Connection, agent_id: &str) -> i64 {
    conn.query_row(
        "SELECT COUNT(*) FROM recent_folders WHERE agent_id = ?1",
        [agent_id],
        |r| r.get(0),
    )
    .unwrap()
}

fn sessions(conn: &Connection) -> i64 {
    conn.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))
        .unwrap()
}

#[test]
fn insert_records_the_folder_newest_first() {
    let fx = Fixture::new();
    let mut conn = fx.conn();
    let (x, y) = (folder(&fx, "x"), folder(&fx, "y"));
    let ok = &fx.ok.id;

    insert(&mut conn, ok, S1, &x).unwrap();
    insert(&mut conn, ok, S2, &y).unwrap();
    assert_eq!(list(&conn, ok), [y.clone(), x.clone()]);
    insert(&mut conn, ok, S3, &x).unwrap();
    assert_eq!(list(&conn, ok), [x.clone(), y.clone()]);

    let key = hub_platform::dir_key(Path::new(&x));
    let rows: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM recent_folders WHERE agent_id = ?1 AND folder_key = ?2",
            [ok, &key],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(rows, 1);
}

#[test]
fn each_agent_has_its_own_list() {
    let fx = Fixture::new();
    let mut conn = fx.conn();
    let (x, z) = (folder(&fx, "x"), folder(&fx, "z"));

    insert(&mut conn, &fx.ok.id, S1, &x).unwrap();
    insert(&mut conn, &fx.off.id, S2, &z).unwrap();
    assert_eq!(list(&conn, &fx.ok.id), [x]);
    assert_eq!(list(&conn, &fx.off.id), [z]);
}

#[test]
fn keeps_thirty_per_agent() {
    let fx = Fixture::new();
    let mut conn = fx.conn();
    let z = folder(&fx, "z");
    insert(&mut conn, &fx.off.id, S1, &z).unwrap();
    let folders: Vec<String> = (0..=30).map(|i| folder(&fx, &format!("f{i:02}"))).collect();
    for (i, f) in folders.iter().enumerate() {
        insert(&mut conn, &fx.ok.id, &format!("ok-{i}"), f).unwrap();
    }

    assert_eq!(rows_of(&conn, &fx.ok.id), 30);
    let newest_first: Vec<String> = folders[1..].iter().rev().cloned().collect();
    assert_eq!(list(&conn, &fx.ok.id), newest_first);
    assert_eq!(list(&conn, &fx.off.id), [z]);
}

#[test]
fn failed_insert_records_nothing() {
    let fx = Fixture::new();
    let mut conn = fx.conn();
    let (x, y) = (folder(&fx, "x"), folder(&fx, "y"));
    let ok = &fx.ok.id;
    insert(&mut conn, ok, S1, &x).unwrap();
    insert(&mut conn, ok, S2, &y).unwrap();
    let before = list(&conn, ok);
    assert_eq!(before, [y.clone(), x.clone()]);

    assert!(matches!(
        insert(&mut conn, ok, S1, &x),
        Err(SessionError::AlreadyAdded)
    ));
    assert_eq!(list(&conn, ok), before);

    let missing = "01JF9Q0000000000000000000";
    assert!(matches!(
        insert(&mut conn, missing, S3, &x),
        Err(SessionError::AgentNotFound)
    ));
    assert_eq!(rows_of(&conn, missing), 0);
    assert_eq!(list(&conn, ok), before);
}

#[test]
fn recent_folders_failure_rolls_back_the_session() {
    let fx = Fixture::new();
    let mut conn = fx.conn();
    let (x, y) = (folder(&fx, "x"), folder(&fx, "y"));
    let ok = &fx.ok.id;
    insert(&mut conn, ok, S1, &x).unwrap();
    let before = list(&conn, ok);
    fx.conn()
        .execute_batch(
            "CREATE TRIGGER fail_recent BEFORE INSERT ON recent_folders
             BEGIN SELECT RAISE(FAIL, 'boom'); END",
        )
        .unwrap();

    assert!(matches!(
        insert(&mut conn, ok, S2, &y),
        Err(SessionError::Internal(_))
    ));
    assert_eq!(sessions(&conn), 1);
    let stored: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sessions WHERE agent_session_id = ?1",
            [S2],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(stored, 0);

    fx.conn().execute_batch("DROP TRIGGER fail_recent").unwrap();
    assert_eq!(list(&conn, ok), before);
}

#[test]
fn removing_an_agent_removes_its_folders() {
    let fx = Fixture::new();
    let mut conn = fx.conn();
    let (x, z) = (folder(&fx, "x"), folder(&fx, "z"));
    insert(&mut conn, &fx.ok.id, S1, &x).unwrap();
    insert(&mut conn, &fx.off.id, S2, &z).unwrap();

    db::remove_agent(&mut conn, &fx.ok.id).unwrap();
    assert_eq!(rows_of(&conn, &fx.ok.id), 0);
    assert_eq!(list(&conn, &fx.off.id), [z]);
}

#[tokio::test]
async fn each_folder_has_a_number_that_orders_every_agent_together() {
    let fx = Fixture::new();
    let mut conn = fx.conn();
    let (ok, off) = (&fx.ok.id, &fx.off.id);
    insert(&mut conn, ok, S1, &folder(&fx, "a")).unwrap();
    insert(&mut conn, off, S2, &folder(&fx, "c")).unwrap();
    insert(&mut conn, ok, S3, &folder(&fx, "b")).unwrap();
    let sessions = fx.open();
    let used = async |agent: &str| {
        let folders = sessions.recent_folders(agent).await.unwrap();
        folders.into_iter().map(|f| f.used).collect::<Vec<_>>()
    };
    let (work, other) = (used(ok).await, used(off).await);
    assert_eq!((work.len(), other.len()), (2, 1));
    assert!(work[0] > other[0], "{work:?} {other:?}");
    assert!(other[0] > work[1], "{work:?} {other:?}");
}

#[tokio::test(start_paused = true)]
async fn prompts_and_resumes_do_not_count() {
    let fx = Fixture::new();
    let mut script = live(json!({"agentSessionId": S1}), json!({}));
    script["history"] = json!({ S1: {"items": []} });
    fx.write_script(script);
    let sessions = fx.open();
    let mut sub = subscribe(&sessions).await;
    let ok = &fx.ok.id;
    let (a, b) = (folder(&fx, "a"), folder(&fx, "b"));
    let id = sessions.create(ok, &a, "").await.unwrap().id;
    insert(&mut fx.conn(), ok, S2, &b).unwrap();
    let expected = [b, a];
    let folders = async || {
        let folders = sessions.recent_folders(ok).await.unwrap();
        folders.into_iter().map(|f| f.path).collect::<Vec<_>>()
    };
    assert_eq!(folders().await, expected);
    sessions.prompt(&id, "hi", &[]).await.unwrap();
    assert_eq!(folders().await, expected);
    sessions.end(&id).await.unwrap();
    until_ended(&mut sub, &id).await;
    assert_eq!(folders().await, expected);
    sessions.resume(&id, None).await.unwrap();
    assert_eq!(folders().await, expected);
}

/// Windows tells folders apart without case.
#[cfg(windows)]
#[test]
fn case_only_differences_are_one_folder() {
    let fx = Fixture::new();
    let mut conn = fx.conn();
    let ok = &fx.ok.id;
    let lower = fx.work_str().to_lowercase();
    insert(&mut conn, ok, S1, &fx.work_str().to_uppercase()).unwrap();
    insert(&mut conn, ok, S2, &lower).unwrap();
    assert_eq!(list(&conn, ok), [lower]);
}
