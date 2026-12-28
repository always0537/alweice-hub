//! `hub.db`: opening it and bringing its tables up to date with numbered migrations.

use std::fmt;
use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, TransactionBehavior};

pub const DB_FILE: &str = "hub.db";

const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// One upgrade of the database. The numbers run over the whole program, not per crate: upgrade
/// `n` brings the database from version `n - 1` to `n`.
#[derive(Debug, Clone, Copy)]
pub struct Migration {
    pub number: u32,
    pub sql: &'static str,
}

/// Those no part has taken: the numbers have gaps.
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
        number: 3,
        sql: include_str!("../migrations/0003_sessions.sql"),
    },
    Migration {
        number: 4,
        sql: include_str!("../migrations/0004_session_resumes.sql"),
    },
    Migration {
        number: 5,
        sql: include_str!("../migrations/0005_default_agent.sql"),
    },
    Migration {
        number: 6,
        sql: include_str!("../migrations/0006_session_marks.sql"),
    },
    Migration {
        number: 8,
        sql: include_str!("../migrations/0008_drop_session_resumes.sql"),
    },
    Migration {
        number: 9,
        sql: include_str!("../migrations/0009_pictures.sql"),
    },
    Migration {
        number: 10,
        sql: include_str!("../migrations/0010_devices.sql"),
    },
    Migration {
        number: 11,
        sql: include_str!("../migrations/0011_push.sql"),
    },
    Migration {
        number: 12,
        sql: include_str!("../migrations/0012_session_title_by_user.sql"),
    },
    Migration {
        number: 13,
        sql: include_str!("../migrations/0013_hub_meta.sql"),
    },
    Migration {
        number: 14,
        sql: include_str!("../migrations/0014_machines.sql"),
    },
    Migration {
        number: 15,
        sql: include_str!("../migrations/0015_recent_folders.sql"),
    },
    Migration {
        number: 16,
        sql: include_str!("../migrations/0016_trash_roots.sql"),
    },
    Migration {
        number: 17,
        sql: include_str!("../migrations/0017_trash_items.sql"),
    },
    Migration {
        number: 18,
        sql: include_str!("../migrations/0018_transfer_placed.sql"),
    },
    Migration {
        number: 19,
        sql: include_str!("../migrations/0019_transfers.sql"),
    },
    Migration {
        number: 20,
        sql: include_str!("../migrations/0020_file_roots.sql"),
    },
    Migration {
        number: 21,
        sql: include_str!("../migrations/0021_plugins.sql"),
    },
    Migration {
        number: 22,
        sql: include_str!("../migrations/0022_project_plugins.sql"),
    },
    Migration {
        number: 23,
        sql: include_str!("../migrations/0023_plugin_pending.sql"),
    },
    Migration {
        number: 24,
        sql: include_str!("../migrations/0024_machine_trusted_build.sql"),
    },
    Migration {
        number: 25,
        sql: include_str!("../migrations/0025_started.sql"),
    },
    Migration {
        number: 26,
        sql: include_str!("../migrations/0026_plugin_settings.sql"),
    },
    Migration {
        number: 27,
        sql: include_str!("../migrations/0027_plugin_removals.sql"),
    },
    Migration {
        number: 28,
        sql: include_str!("../migrations/0028_project_switches.sql"),
    },
    Migration {
        number: 29,
        sql: include_str!("../migrations/0029_project_files.sql"),
    },
];

pub const NEWER_MESSAGE: &str = "This data folder was created by a newer version.";

#[derive(Debug)]
pub enum StoreError {
    /// The database's version is above the last upgrade this program knows.
    Newer,
    /// The program was built with a wrong list of upgrades; the database was not opened.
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

/// Opens `<data_dir>/hub.db` (created when missing; the folder must exist) in WAL mode with a
/// 5 s busy timeout, and runs the upgrades it lacks. `all` may be in any order; when its numbers
/// are not exactly 1 to N, this fails before it touches the database.
///
/// A transaction that reads before it writes must begin `Immediate`: once it has read, SQLite
/// answers "database is locked" at once, without the busy timeout, when another connection is
/// writing or has written since.
pub fn open_all(data_dir: &Path, all: &[Migration]) -> Result<Connection, StoreError> {
    let sorted = in_order(all);
    check_numbers(&sorted)?;
    open_sorted(data_dir, &sorted)
}

/// Opens a database with only some of the upgrades, whose numbers may have gaps, for the tests
/// of one part. `schema_version` holds how many ran, so open one database with one list only.
#[cfg(feature = "testing")]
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

/// Gives this install its id the first time the database is opened with `hub_meta`. A database
/// held at an older version (tests opening with fewer upgrades) has no table and gets none.
fn ensure_hub_id(conn: &Connection) -> rusqlite::Result<()> {
    if !has_hub_meta(conn)? {
        return Ok(());
    }
    // `OR IGNORE` on the single row's key: when two processes open a new database at once, the
    // id written first stays.
    conn.execute(
        "INSERT OR IGNORE INTO hub_meta (id, hub_id) VALUES (1, ?1)",
        [ulid::Ulid::new().to_string()],
    )?;
    Ok(())
}

/// This install's id (a ULID) from `hub_meta`; `None` when the database has no such table yet
/// or no row in it.
pub fn hub_id(conn: &Connection) -> rusqlite::Result<Option<String>> {
    if !has_hub_meta(conn)? {
        return Ok(None);
    }
    conn.query_row("SELECT hub_id FROM hub_meta WHERE id = 1", [], |r| r.get(0))
        .optional()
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

/// Another connection in the middle of a write, which it commits a second from now: well under
/// the 5 s busy timeout. The database must be there already: this runs no upgrades. Join it before
/// the folder is deleted.
#[cfg(feature = "testing")]
pub fn write_elsewhere(data_dir: &Path) -> std::thread::JoinHandle<()> {
    let other = Connection::open(data_dir.join(DB_FILE)).unwrap();
    other.busy_timeout(BUSY_TIMEOUT).unwrap();
    other
        .execute_batch("BEGIN IMMEDIATE; UPDATE hub_meta SET hub_id = hub_id;")
        .unwrap();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(1));
        other.execute_batch("COMMIT").unwrap();
    })
}

#[cfg(test)]
mod tests;
