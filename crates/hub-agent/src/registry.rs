//! The registered agents, in the `agents` table (made by hub-core's `0002_agents.sql`). A row
//! keeps the kind, the folder (`NULL` = the kind's default folder) and the name, plus the keys
//! the unique indexes use to refuse duplicates. Status is never stored: it is checked each time
//! an agent is shown.

use std::path::{Path, PathBuf};

use rusqlite::{Connection, ErrorCode, OptionalExtension, Transaction, params};
use serde::Serialize;

use crate::{
    AgentEnv, AgentError, Status, adapters, clean_name, cli_not_found_hint, dir_key, dir_path,
    name_key, resolve_dir, status,
};

/// An agent as the API shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Agent {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub kind_name: String,
    pub is_default_dir: bool,
    /// The folder in use; the kind's default folder when `is_default_dir`.
    pub dir_path: String,
    pub status: Status,
    pub hint: Option<String>,
}

struct Row {
    id: String,
    kind: String,
    dir: Option<String>,
    name: String,
}

const COLUMNS: &str = "id, kind, dir, name";

fn row(r: &rusqlite::Row) -> rusqlite::Result<Row> {
    Ok(Row {
        id: r.get(0)?,
        kind: r.get(1)?,
        dir: r.get(2)?,
        name: r.get(3)?,
    })
}

fn db(e: rusqlite::Error) -> AgentError {
    AgentError::Db(e.to_string())
}

/// Checks the agent's status now.
fn view(row: Row, env: &AgentEnv) -> Agent {
    let dir = row.dir.as_deref().map(Path::new);
    let Some(kind) = adapters::find(&row.kind) else {
        // A kind this version no longer has: shown, never dropped.
        return Agent {
            hint: Some(cli_not_found_hint(&row.kind)),
            kind_name: row.kind.clone(),
            id: row.id,
            name: row.name,
            kind: row.kind,
            is_default_dir: row.dir.is_none(),
            dir_path: row.dir.unwrap_or_default(),
            status: Status::CliNotFound,
        };
    };
    let path = dir_path(kind, &env.home, dir);
    let state = status(kind, env, dir);
    Agent {
        hint: kind.hint(state, &path, dir.is_none()),
        id: row.id,
        name: row.name,
        kind: row.kind,
        kind_name: kind.kind_name().to_string(),
        is_default_dir: dir.is_none(),
        dir_path: path.display().to_string(),
        status: state,
    }
}

/// Every agent, by name (case-folded), each with its status checked now.
pub fn list(conn: &Connection, env: &AgentEnv) -> Result<Vec<Agent>, AgentError> {
    let mut stmt = conn
        .prepare(&format!(
            "SELECT {COLUMNS} FROM agents ORDER BY name_key, id"
        ))
        .map_err(db)?;
    let rows = stmt
        .query_map([], row)
        .map_err(db)?
        .collect::<rusqlite::Result<Vec<Row>>>()
        .map_err(db)?;
    Ok(rows.into_iter().map(|r| view(r, env)).collect())
}

fn find_row(conn: &Connection, id: &str) -> Result<Option<Row>, AgentError> {
    conn.query_row(
        &format!("SELECT {COLUMNS} FROM agents WHERE id = ?1"),
        [id],
        row,
    )
    .optional()
    .map_err(db)
}

pub fn get(conn: &Connection, env: &AgentEnv, id: &str) -> Result<Agent, AgentError> {
    find_row(conn, id)?
        .map(|r| view(r, env))
        .ok_or(AgentError::NotFound)
}

fn name_owner(conn: &Connection, key: &str) -> Result<Option<(String, String)>, AgentError> {
    conn.query_row(
        "SELECT id, name FROM agents WHERE name_key = ?1",
        [key],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
    .map_err(db)
}

fn dir_owner(conn: &Connection, kind: &str, key: &str) -> Result<Option<String>, AgentError> {
    conn.query_row(
        "SELECT name FROM agents WHERE kind = ?1 AND dir_key = ?2",
        [kind, key],
        |r| r.get(0),
    )
    .optional()
    .map_err(db)
}

/// What a request to add an agent asked for.
pub struct NewAgent<'a> {
    pub kind: &'a str,
    /// `None`: the kind's default folder.
    pub dir: Option<&'a str>,
    pub name: &'a str,
}

/// A row about to be written, already checked.
struct Insert {
    id: String,
    kind: &'static str,
    dir: Option<PathBuf>,
    dir_key: String,
    /// The folder as shown in messages.
    dir_path: PathBuf,
    name: String,
    name_key: String,
}

/// Turns a unique index refusing the row into the error it stands for (two requests adding the
/// same folder or name at once both pass the checks; the index stops the second).
fn insert(tx: &Transaction, new: &Insert) -> Result<(), AgentError> {
    let result = tx.execute(
        "INSERT INTO agents (id, kind, dir, dir_key, name, name_key)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            new.id,
            new.kind,
            new.dir.as_ref().map(|d| d.to_string_lossy().into_owned()),
            new.dir_key,
            new.name,
            new.name_key,
        ],
    );
    match result {
        Ok(_) => Ok(()),
        Err(rusqlite::Error::SqliteFailure(e, Some(msg)))
            if e.code == ErrorCode::ConstraintViolation && msg.contains("agents.name_key") =>
        {
            Err(AgentError::DuplicateName(new.name.clone()))
        }
        Err(rusqlite::Error::SqliteFailure(e, Some(msg)))
            if e.code == ErrorCode::ConstraintViolation && msg.contains("agents.dir_key") =>
        {
            let owner = dir_owner(tx, new.kind, &new.dir_key)?.unwrap_or_default();
            Err(AgentError::DuplicateDir(
                new.dir_path.display().to_string(),
                owner,
            ))
        }
        Err(e) => Err(db(e)),
    }
}

/// Checks, in this order: kind, name, folder (absolute, allowed for the kind, exists), folder
/// already registered, name already used. Then writes the row.
pub fn add(conn: &mut Connection, env: &AgentEnv, new: NewAgent) -> Result<Agent, AgentError> {
    let kind =
        adapters::find(new.kind).ok_or_else(|| AgentError::UnknownKind(new.kind.to_string()))?;
    let name = clean_name(new.name)?;
    let dir = resolve_dir(kind, &env.home, new.dir)?;
    let path = dir_path(kind, &env.home, dir.as_deref());
    if !path.is_dir() {
        return Err(AgentError::DirNotFound(path.display().to_string()));
    }
    let row = Insert {
        id: ulid::Ulid::new().to_string(),
        kind: kind.kind(),
        dir_key: dir_key(dir.as_deref()),
        dir,
        dir_path: path,
        name_key: name_key(&name),
        name,
    };
    let tx = conn.transaction().map_err(db)?;
    if let Some(owner) = dir_owner(&tx, row.kind, &row.dir_key)? {
        return Err(AgentError::DuplicateDir(
            row.dir_path.display().to_string(),
            owner,
        ));
    }
    if name_owner(&tx, &row.name_key)?.is_some() {
        return Err(AgentError::DuplicateName(row.name));
    }
    insert(&tx, &row)?;
    tx.commit().map_err(db)?;
    get(conn, env, &row.id)
}

/// Gives an agent a new name; it may differ from its current name only in case.
pub fn rename(
    conn: &mut Connection,
    env: &AgentEnv,
    id: &str,
    name: &str,
) -> Result<Agent, AgentError> {
    let tx = conn.transaction().map_err(db)?;
    if find_row(&tx, id)?.is_none() {
        return Err(AgentError::NotFound);
    }
    let name = clean_name(name)?;
    let key = name_key(&name);
    if name_owner(&tx, &key)?.is_some_and(|(owner, _)| owner != id) {
        return Err(AgentError::DuplicateName(name));
    }
    let result = tx.execute(
        "UPDATE agents SET name = ?1, name_key = ?2 WHERE id = ?3",
        params![name, key, id],
    );
    match result {
        Ok(_) => {}
        Err(rusqlite::Error::SqliteFailure(e, _)) if e.code == ErrorCode::ConstraintViolation => {
            return Err(AgentError::DuplicateName(name));
        }
        Err(e) => return Err(db(e)),
    }
    tx.commit().map_err(db)?;
    get(conn, env, id)
}

/// Removes the agent's row; nothing in its folder is touched.
pub fn remove(conn: &Connection, id: &str) -> Result<(), AgentError> {
    match conn
        .execute("DELETE FROM agents WHERE id = ?1", [id])
        .map_err(db)?
    {
        0 => Err(AgentError::NotFound),
        _ => Ok(()),
    }
}

#[cfg(test)]
pub(crate) mod tests;
