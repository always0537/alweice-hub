use std::path::Path;

use rusqlite::types::{FromSql, FromSqlResult, ValueRef};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};

#[cfg(test)]
mod tests;

const FOLDERS_KEPT: i64 = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EndReason {
    Exit,
    HubStopped,
}

impl EndReason {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            EndReason::Exit => "exit",
            EndReason::HubStopped => "hub-stopped",
        }
    }
}

impl FromSql for EndReason {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<EndReason> {
        Ok(match value.as_str()? {
            "exit" => EndReason::Exit,
            _ => EndReason::HubStopped,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Record {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) shell: String,
    pub(crate) cwd: String,
    pub(crate) created_at: i64,
    pub(crate) last_typed_at: Option<i64>,
    pub(crate) pinned_at: Option<i64>,
    pub(crate) end_reason: Option<EndReason>,
}

impl Record {
    fn read(row: &Row) -> rusqlite::Result<Record> {
        Ok(Record {
            id: row.get("id")?,
            name: row.get("name")?,
            shell: row.get("shell")?,
            cwd: row.get("cwd")?,
            created_at: row.get("created_at")?,
            last_typed_at: row.get("last_typed_at")?,
            pinned_at: row.get("pinned_at")?,
            end_reason: row.get("end_reason")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RecentFolder {
    pub(crate) path: String,
    pub(crate) used: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LastUsed {
    pub(crate) shell: Option<String>,
    pub(crate) folders: Vec<RecentFolder>,
}

pub(crate) fn list(conn: &Connection) -> rusqlite::Result<Vec<Record>> {
    let mut stmt = conn.prepare("SELECT * FROM terminals ORDER BY id")?;
    stmt.query_map([], Record::read)?.collect()
}

pub(crate) fn end_all_running(conn: &Connection) -> rusqlite::Result<()> {
    let reason = EndReason::HubStopped.as_str();
    let sql = "UPDATE terminals SET end_reason = ?1 WHERE end_reason IS NULL";
    conn.execute(sql, [reason]).map(|_| ())
}

pub(crate) fn insert(conn: &mut Connection, new: &Record) -> rusqlite::Result<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute(
        "INSERT INTO terminals (id, name, shell, cwd, created_at, last_typed_at, pinned_at,
                                end_reason)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            new.id,
            new.name,
            new.shell,
            new.cwd,
            new.created_at,
            new.last_typed_at,
            new.pinned_at,
            new.end_reason.map(EndReason::as_str),
        ],
    )?;
    remember_use(&tx, &new.shell, &new.cwd)?;
    tx.commit()
}

pub(crate) fn save(conn: &Connection, terminal: &Record) -> rusqlite::Result<()> {
    let changed = params![
        terminal.id,
        terminal.name,
        terminal.last_typed_at,
        terminal.pinned_at,
        terminal.end_reason.map(EndReason::as_str),
    ];
    conn.execute(
        "UPDATE terminals SET name = ?2, last_typed_at = ?3, pinned_at = ?4, end_reason = ?5
         WHERE id = ?1",
        changed,
    )?;
    Ok(())
}

pub(crate) fn save_started(conn: &mut Connection, terminal: &Record) -> rusqlite::Result<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    save(&tx, terminal)?;
    remember_use(&tx, &terminal.shell, &terminal.cwd)?;
    tx.commit()
}

pub(crate) fn remove(conn: &Connection, id: &str) -> rusqlite::Result<()> {
    let sql = "DELETE FROM terminals WHERE id = ?1";
    conn.execute(sql, [id]).map(|_| ())
}

fn remember_use(tx: &Transaction, shell: &str, path: &str) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT INTO terminal_settings (id, last_shell) VALUES (1, ?1)
         ON CONFLICT (id) DO UPDATE SET last_shell = excluded.last_shell",
        [shell],
    )?;
    tx.execute(
        "INSERT INTO terminal_folders (folder_key, path, used)
         VALUES (?1, ?2, (SELECT COALESCE(MAX(used), 0) + 1 FROM terminal_folders))
         ON CONFLICT (folder_key) DO UPDATE SET path = excluded.path, used = excluded.used",
        [&hub_platform::dir_key(Path::new(path)), path],
    )?;
    tx.execute(
        "DELETE FROM terminal_folders WHERE folder_key NOT IN (
             SELECT folder_key FROM terminal_folders ORDER BY used DESC LIMIT ?1
         )",
        [FOLDERS_KEPT],
    )?;
    Ok(())
}

pub(crate) fn last_used(conn: &Connection) -> rusqlite::Result<LastUsed> {
    let sql = "SELECT last_shell FROM terminal_settings";
    let shell = conn.query_row(sql, [], |row| row.get(0)).optional()?;
    let mut stmt = conn.prepare("SELECT path, used FROM terminal_folders ORDER BY used DESC")?;
    let folders = stmt.query_map([], |row| {
        Ok(RecentFolder {
            path: row.get(0)?,
            used: row.get(1)?,
        })
    })?;
    Ok(LastUsed {
        shell,
        folders: folders.collect::<rusqlite::Result<_>>()?,
    })
}
