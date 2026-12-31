use std::fmt;
use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, TransactionBehavior};

pub const DB_FILE: &str = "hub.db";

pub const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy)]
pub struct Migration {
    pub number: u32,
    pub sql: &'static str,
}

pub const MIGRATIONS: &[Migration] = &[
    Migration {
        number: 1,
        sql: include_str!("../migrations/0001_init.sql"),
    },
    Migration {
        number: 2,
        sql: include_str!("../migrations/0002_agents.sql"),
    },
    Migration {
        number: 10,
        sql: include_str!("../migrations/0010_devices.sql"),
    },
    Migration {
        number: 13,
        sql: include_str!("../migrations/0013_hub_meta.sql"),
    },
];

pub const NEWER_MESSAGE: &str = "This data folder was created by a newer version.";

#[derive(Debug)]
pub enum StoreError {
    Newer,
    Numbering(String),
    Sqlite(rusqlite::Error),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::Newer => f.write_str(NEWER_MESSAGE),
            StoreError::Numbering(what) => write!(
                f,
                "The database upgrades of this build are not numbered 1 to N: {what}"
            ),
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

/// A transaction that reads before it writes must begin `Immediate`: once it has read, SQLite
/// answers "database is locked" at once, without the busy timeout, when another connection is
/// writing or has written since.
pub fn open_all(data_dir: &Path, all: &[Migration]) -> Result<Connection, StoreError> {
    let sorted = in_order(all);
    check_numbers(&sorted)?;
    open_sorted(data_dir, &sorted)
}

#[cfg(any(test, feature = "testing"))]
pub fn open_partial(data_dir: &Path, migrations: &[Migration]) -> Result<Connection, StoreError> {
    open_sorted(data_dir, &in_order(migrations))
}

fn in_order(migrations: &[Migration]) -> Vec<Migration> {
    let mut sorted = migrations.to_vec();
    sorted.sort_by_key(|m| m.number);
    sorted
}

fn check_numbers(sorted: &[Migration]) -> Result<(), StoreError> {
    if let Some(first) = sorted.first()
        && first.number != 1
    {
        return Err(StoreError::Numbering(format!("starts at {}", first.number)));
    }
    for pair in sorted.windows(2) {
        let (before, after) = (pair[0].number, pair[1].number);
        if after == before {
            return Err(StoreError::Numbering(format!("{after} twice")));
        }
        if after != before + 1 {
            return Err(StoreError::Numbering(format!("missing {}", before + 1)));
        }
    }
    Ok(())
}

fn open_sorted(data_dir: &Path, migrations: &[Migration]) -> Result<Connection, StoreError> {
    let mut conn = Connection::open(data_dir.join(DB_FILE))?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    conn.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))?;
    migrate(&mut conn, migrations)?;
    ensure_hub_id(&conn)?;
    Ok(conn)
}

fn has_hub_meta(conn: &Connection) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'hub_meta')",
        [],
        |r| r.get(0),
    )
}

fn ensure_hub_id(conn: &Connection) -> rusqlite::Result<()> {
    if !has_hub_meta(conn)? {
        return Ok(());
    }
    conn.execute(
        "INSERT OR IGNORE INTO hub_meta (id, hub_id) VALUES (1, ?1)",
        [ulid::Ulid::new().to_string()],
    )?;
    Ok(())
}

pub fn hub_id(conn: &Connection) -> rusqlite::Result<Option<String>> {
    if !has_hub_meta(conn)? {
        return Ok(None);
    }
    conn.query_row("SELECT hub_id FROM hub_meta WHERE id = 1", [], |r| r.get(0))
        .optional()
}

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

fn migrate(conn: &mut Connection, migrations: &[Migration]) -> Result<(), StoreError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let current = version(&tx)?;
    if current > migrations.len() {
        return Err(StoreError::Newer);
    }
    if current == migrations.len() {
        return Ok(());
    }
    for migration in &migrations[current..] {
        tx.execute_batch(migration.sql)?;
    }
    tx.execute("DELETE FROM schema_version", [])?;
    tx.execute(
        "INSERT INTO schema_version (version) VALUES (?1)",
        [migrations.len() as i64],
    )?;
    tx.commit()?;
    Ok(())
}

#[cfg(any(test, feature = "testing"))]
pub fn write_elsewhere(data_dir: &Path) -> std::thread::JoinHandle<()> {
    write_elsewhere_for(data_dir, Duration::from_secs(1))
}

#[cfg(any(test, feature = "testing"))]
pub fn write_elsewhere_for(data_dir: &Path, held: Duration) -> std::thread::JoinHandle<()> {
    let other = Connection::open(data_dir.join(DB_FILE)).unwrap();
    other.busy_timeout(BUSY_TIMEOUT).unwrap();
    other
        .execute_batch("BEGIN IMMEDIATE; UPDATE hub_meta SET hub_id = hub_id;")
        .unwrap();
    std::thread::spawn(move || {
        std::thread::sleep(held);
        other.execute_batch("COMMIT").unwrap();
    })
}

#[cfg(test)]
mod tests;
