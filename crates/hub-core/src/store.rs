//! `hub.db`: opening it and bringing its tables up to date. The core and `password set` both open
//! the database only through [`open`].

use std::fmt;
use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, TransactionBehavior};

pub const DB_FILE: &str = "hub.db";

/// Numbered upgrades; entry `n` brings the database from version `n` to `n + 1`.
const MIGRATIONS: &[&str] = &[include_str!("../migrations/0001_init.sql")];

pub const NEWER_MESSAGE: &str = "This data folder was created by a newer version.";

#[derive(Debug)]
pub enum StoreError {
    /// The database's version is above the last upgrade this program knows.
    Newer,
    Sqlite(rusqlite::Error),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::Newer => f.write_str(NEWER_MESSAGE),
            StoreError::Sqlite(e) => write!(f, "Cannot open the database: {e}"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> Self {
        StoreError::Sqlite(e)
    }
}

/// Opens `<data_dir>/hub.db` (created when missing; the folder must exist) in WAL mode with a
/// 5 s busy timeout, and runs the upgrades it lacks.
pub fn open(data_dir: &Path) -> Result<Connection, StoreError> {
    open_with(data_dir, MIGRATIONS)
}

pub(crate) fn open_with(data_dir: &Path, migrations: &[&str]) -> Result<Connection, StoreError> {
    let mut conn = Connection::open(data_dir.join(DB_FILE))?;
    conn.busy_timeout(Duration::from_secs(5))?;
    conn.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))?;
    migrate(&mut conn, migrations)?;
    Ok(conn)
}

/// The version recorded in `schema_version`; 0 for an empty database.
pub fn version(conn: &Connection) -> Result<usize, rusqlite::Error> {
    let has_table: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'schema_version')",
        [],
        |r| r.get(0),
    )?;
    if !has_table {
        return Ok(0);
    }
    let v: Option<i64> = conn
        .query_row("SELECT version FROM schema_version", [], |r| r.get(0))
        .optional()?;
    Ok(v.unwrap_or(0).max(0) as usize)
}

/// Runs every missing upgrade and records the new version in one transaction: a failing upgrade
/// leaves the database as it was.
fn migrate(conn: &mut Connection, migrations: &[&str]) -> Result<(), StoreError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let current = version(&tx)?;
    if current > migrations.len() {
        return Err(StoreError::Newer);
    }
    if current == migrations.len() {
        return Ok(());
    }
    for sql in &migrations[current..] {
        tx.execute_batch(sql)?;
    }
    tx.execute("DELETE FROM schema_version", [])?;
    tx.execute(
        "INSERT INTO schema_version (version) VALUES (?1)",
        [migrations.len() as i64],
    )?;
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tables(conn: &Connection) -> Vec<String> {
        let mut stmt = conn
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
            .unwrap();
        stmt.query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    #[test]
    fn store_new_folder_gets_version_1() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 1);
        assert_eq!(
            tables(&conn),
            vec!["auth", "login_sessions", "schema_version"]
        );
        let mode: String = conn
            .query_row("PRAGMA journal_mode", [], |r| r.get(0))
            .unwrap();
        assert_eq!(mode, "wal");
        assert!(dir.path().join(DB_FILE).is_file());
    }

    #[test]
    fn store_at_version_1_is_not_upgraded_again() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open(dir.path()).unwrap();
        conn.execute("INSERT INTO auth (id, password_hash) VALUES (1, 'h')", [])
            .unwrap();
        drop(conn);
        // 0001 uses plain CREATE TABLE: running it again would fail.
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 1);
        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM auth", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn store_newer_database_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open(dir.path()).unwrap();
        conn.execute("UPDATE schema_version SET version = 99", [])
            .unwrap();
        drop(conn);
        let err = open(dir.path()).unwrap_err();
        assert!(matches!(err, StoreError::Newer));
        assert_eq!(
            err.to_string(),
            "This data folder was created by a newer version."
        );
    }

    #[test]
    fn store_failed_upgrade_rolls_back() {
        let dir = tempfile::tempdir().unwrap();
        drop(open(dir.path()).unwrap());
        let broken = [
            MIGRATIONS[0],
            "CREATE TABLE half_done (a INTEGER); THIS IS NOT SQL;",
        ];
        assert!(matches!(
            open_with(dir.path(), &broken),
            Err(StoreError::Sqlite(_))
        ));
        let conn = open(dir.path()).unwrap();
        assert_eq!(version(&conn).unwrap(), 1);
        assert!(!tables(&conn).contains(&"half_done".to_string()));
    }

    #[test]
    fn store_failed_first_upgrade_leaves_an_empty_database() {
        let dir = tempfile::tempdir().unwrap();
        let broken = ["CREATE TABLE schema_version (version INTEGER); NOT SQL;"];
        assert!(open_with(dir.path(), &broken).is_err());
        let conn = Connection::open(dir.path().join(DB_FILE)).unwrap();
        assert_eq!(version(&conn).unwrap(), 0);
        assert!(tables(&conn).is_empty());
    }

    #[test]
    fn store_auth_holds_at_most_one_row() {
        let dir = tempfile::tempdir().unwrap();
        let conn = open(dir.path()).unwrap();
        conn.execute("INSERT INTO auth (id, password_hash) VALUES (1, 'h')", [])
            .unwrap();
        assert!(
            conn.execute("INSERT INTO auth (id, password_hash) VALUES (2, 'h')", [])
                .is_err()
        );
    }
}
