use super::*;

const A: &str = "CREATE TABLE schema_version (version INTEGER NOT NULL); CREATE TABLE a (x);";
const B: &str = "CREATE TABLE b (x);";
const C: &str = "CREATE TABLE c (x);";

fn numbered(list: &[(u32, &'static str)]) -> Vec<Migration> {
    list.iter()
        .map(|&(number, sql)| Migration { number, sql })
        .collect()
}

fn tables(conn: &Connection) -> Vec<String> {
    conn.prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// `open_all` refuses the list for `what`, and creates no database.
fn assert_refused(list: &[(u32, &'static str)], what: &str) {
    let dir = tempfile::tempdir().unwrap();
    let err = open_all(dir.path(), &numbered(list)).unwrap_err();
    assert!(matches!(err, StoreError::Numbering(_)));
    assert_eq!(
        err.to_string(),
        format!("The database upgrades of this build are not numbered 1 to N: {what}")
    );
    assert!(!dir.path().join(DB_FILE).exists());
}

#[test]
fn open_all_refuses_a_gap() {
    assert_refused(&[(1, A), (2, B), (4, C)], "missing 3");
}

#[test]
fn open_all_refuses_a_duplicate() {
    assert_refused(&[(1, A), (2, B), (2, C)], "2 twice");
}

#[test]
fn open_all_refuses_a_start_other_than_one() {
    assert_refused(&[(2, A), (3, B)], "starts at 2");
}

#[test]
fn open_all_runs_in_number_order() {
    // Each upgrade fails unless the one before it has run.
    let list = numbered(&[
        (3, "ALTER TABLE b RENAME TO c;"),
        (1, A),
        (2, "ALTER TABLE a RENAME TO b;"),
    ]);
    let dir = tempfile::tempdir().unwrap();
    let conn = open_all(dir.path(), &list).unwrap();
    assert_eq!(tables(&conn), ["c", "schema_version"]);
    assert_eq!(version(&conn).unwrap(), 3);
}

#[cfg(feature = "testing")]
#[test]
fn open_partial_runs_only_the_given_migrations() {
    // Out of order: 2 needs the table of 1.
    let list = numbered(&[(13, C), (2, "ALTER TABLE a RENAME TO b;"), (1, A)]);
    let dir = tempfile::tempdir().unwrap();
    let conn = open_partial(dir.path(), &list).unwrap();
    assert_eq!(tables(&conn), ["b", "c", "schema_version"]);
    assert_eq!(version(&conn).unwrap(), 3);
}
