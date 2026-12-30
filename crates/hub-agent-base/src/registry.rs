use std::collections::HashMap;
use std::path::{Path, PathBuf};

use rusqlite::{
    Connection, ErrorCode, OptionalExtension, Transaction, TransactionBehavior, params,
};
use serde::Serialize;

use crate::{
    AgentEnv, AgentError, AgentKind, Kinds, Status, clean_name, cli_not_found_hint, dir_key,
    dir_path, name_key, resolve_dir, status_but_sign_in, status_with_cli,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Agent {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub kind_name: String,
    pub is_default_dir: bool,
    pub dir_path: String,
    pub status: Status,
    pub hint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub id: String,
    pub kind: String,
    pub dir: Option<String>,
    pub name: String,
}

const COLUMNS: &str = "id, kind, dir, name";

fn record_of(r: &rusqlite::Row) -> rusqlite::Result<Record> {
    Ok(Record {
        id: r.get(0)?,
        kind: r.get(1)?,
        dir: r.get(2)?,
        name: r.get(3)?,
    })
}

fn db(e: rusqlite::Error) -> AgentError {
    AgentError::Db(e.to_string())
}

pub fn show(records: Vec<Record>, env: &AgentEnv, kinds: &Kinds) -> Vec<Agent> {
    show_with(records, env, status_with_cli, kinds)
}

pub fn show_one(record: Record, env: &AgentEnv, kinds: &Kinds) -> Agent {
    show(vec![record], env, kinds).remove(0)
}

pub fn show_but_sign_in(records: Vec<Record>, env: &AgentEnv, kinds: &Kinds) -> Vec<Agent> {
    show_with(records, env, status_but_sign_in, kinds)
}

fn show_with(
    records: Vec<Record>,
    env: &AgentEnv,
    status_of: impl Fn(&dyn AgentKind, &AgentEnv, Option<&Path>, bool) -> Status,
    kinds: &Kinds,
) -> Vec<Agent> {
    let mut cli_found: HashMap<String, bool> = HashMap::new();
    records
        .into_iter()
        .map(|record| {
            let Some(kind) = kinds.find(&record.kind) else {
                return Agent {
                    hint: Some(cli_not_found_hint(&record.kind)),
                    kind_name: record.kind.clone(),
                    id: record.id,
                    name: record.name,
                    kind: record.kind,
                    is_default_dir: record.dir.is_none(),
                    dir_path: record.dir.unwrap_or_default(),
                    status: Status::CliNotFound,
                };
            };
            let found = *cli_found
                .entry(record.kind.clone())
                .or_insert_with(|| env.find_cli(kind).is_some());
            let dir = record.dir.as_deref().map(Path::new);
            let path = dir_path(kind, &env.home, dir);
            let state = status_of(kind, env, dir, found);
            Agent {
                hint: kind.hint(state, &path, dir.is_none()),
                id: record.id,
                name: record.name,
                kind: record.kind,
                kind_name: kind.kind_name().to_string(),
                is_default_dir: dir.is_none(),
                dir_path: path.display().to_string(),
                status: state,
            }
        })
        .collect()
}

pub fn records(conn: &Connection) -> Result<Vec<Record>, AgentError> {
    let mut stmt = conn
        .prepare(&format!(
            "SELECT {COLUMNS} FROM agents ORDER BY name_key, id"
        ))
        .map_err(db)?;
    stmt.query_map([], record_of)
        .map_err(db)?
        .collect::<rusqlite::Result<Vec<Record>>>()
        .map_err(db)
}

fn find_record(conn: &Connection, id: &str) -> Result<Option<Record>, AgentError> {
    conn.query_row(
        &format!("SELECT {COLUMNS} FROM agents WHERE id = ?1"),
        [id],
        record_of,
    )
    .optional()
    .map_err(db)
}

pub fn record(conn: &Connection, id: &str) -> Result<Record, AgentError> {
    find_record(conn, id)?.ok_or(AgentError::NotFound)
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

pub struct NewAgent<'a> {
    pub kind: &'a str,
    pub dir: Option<&'a str>,
    pub name: &'a str,
}

#[derive(Debug, Clone)]
pub struct Prepared {
    #[doc(hidden)]
    pub id: String,
    #[doc(hidden)]
    pub kind: &'static str,
    #[doc(hidden)]
    pub dir: Option<PathBuf>,
    #[doc(hidden)]
    pub dir_key: String,
    #[doc(hidden)]
    pub dir_path: PathBuf,
    #[doc(hidden)]
    pub name: String,
    #[doc(hidden)]
    pub name_key: String,
}

pub fn prepare(env: &AgentEnv, new: NewAgent, kinds: &Kinds) -> Result<Prepared, AgentError> {
    let kind = kinds
        .find(new.kind)
        .ok_or_else(|| AgentError::UnknownKind(new.kind.to_string()))?;
    let name = clean_name(new.name)?;
    let dir = resolve_dir(kind, &env.home, new.dir)?;
    let path = dir_path(kind, &env.home, dir.as_deref());
    if dir.is_some() && !path.is_dir() {
        return Err(AgentError::DirNotFound(path.display().to_string()));
    }
    Ok(Prepared {
        id: ulid::Ulid::new().to_string(),
        kind: kind.kind(),
        dir_key: dir_key(dir.as_deref()),
        dir,
        dir_path: path,
        name_key: name_key(&name),
        name,
    })
}

#[doc(hidden)]
pub fn write(tx: &Transaction, new: &Prepared) -> Result<(), AgentError> {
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

pub fn insert(conn: &mut Connection, new: &Prepared) -> Result<Record, AgentError> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(db)?;
    if let Some(owner) = dir_owner(&tx, new.kind, &new.dir_key)? {
        return Err(AgentError::DuplicateDir(
            new.dir_path.display().to_string(),
            owner,
        ));
    }
    if name_owner(&tx, &new.name_key)?.is_some() {
        return Err(AgentError::DuplicateName(new.name.clone()));
    }
    write(&tx, new)?;
    tx.commit().map_err(db)?;
    record(conn, &new.id)
}

pub fn rename(conn: &mut Connection, id: &str, name: &str) -> Result<Record, AgentError> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(db)?;
    if find_record(&tx, id)?.is_none() {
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
    record(conn, id)
}

pub fn remove(conn: &Connection, id: &str) -> Result<(), AgentError> {
    match conn
        .execute("DELETE FROM agents WHERE id = ?1", [id])
        .map_err(db)?
    {
        0 => Err(AgentError::NotFound),
        _ => Ok(()),
    }
}
