//! The folders made the root of the file panel (PRD-43), the 10 most recent of this machine, so
//! every browser gets the same list.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use axum::body::Bytes;
use axum::extract::State;
use axum::extract::rejection::BytesRejection;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use hub_base::Db;
use hub_base::auth::Auth;
use hub_base::error::ApiError;
use hub_base::log::Log;
use rusqlite::{Connection, params};
use serde_json::{Value, json};

use super::list::open_dir;
use crate::FilesState;

pub(crate) const ROOTS_PATH: &str = "/api/files/roots";

/// How many folders are kept.
const KEPT: i64 = 10;

/// `GET /api/files/roots`: `{"folders": [{"path"}]}`, the most recent first. Whether they still
/// exist is deliberately not checked.
pub(crate) async fn list(
    State(state): State<FilesState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
) -> Response {
    if let Err(e) = hub_base::auth::allow_browser(auth.as_deref(), &headers) {
        return e.into_response();
    }
    match state.db.call(|conn| entries(conn)).await {
        Ok(paths) => {
            let folders: Vec<Value> = paths.iter().map(|p| json!({ "path": p })).collect();
            Json(json!({ "folders": folders })).into_response()
        }
        Err(e) => state.internal("list the root folders", e).into_response(),
    }
}

/// `POST /api/files/roots` with `{"path": <folder>}`: `204` once it is first in the list. The
/// home folder is `204` too and not kept: the web app always shows it. One that cannot be opened
/// answers as `GET /api/files/list` does.
pub(crate) async fn add(
    State(state): State<FilesState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    match run(&state, auth.as_deref(), &headers, body).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => e.into_response(),
    }
}

async fn run(
    state: &FilesState,
    auth: Option<&Auth>,
    headers: &HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Result<(), ApiError> {
    const DOING: &str = "record a root folder";
    hub_base::auth::allow_browser(auth, headers)?;
    let body = hub_base::body::object(body)?;
    let raw = hub_base::body::string_field(&body, "path")?;
    let Some(home) = state.config.home.clone() else {
        return Err(state.internal(DOING, hub_platform::NO_HOME_MESSAGE));
    };
    let path = super::normalize_path(raw, &home)?;
    if hub_platform::dir_key(&path) == hub_platform::dir_key(&home) {
        return Ok(());
    }
    let path = tokio::task::spawn_blocking(move || open_dir(&path).map(|_| path))
        .await
        .map_err(|e| state.internal(DOING, e))?
        .map_err(|e| e.into_api())?;
    state
        .db
        .call(move |conn| record(conn, &path))
        .await
        .map_err(|e| state.internal(DOING, e))
}

/// Puts `path`, already normalized, first in the list and drops whatever falls past the last
/// kept place.
fn record(conn: &mut Connection, path: &Path) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    tx.execute(
        "INSERT INTO file_roots (folder_key, path, used)
         VALUES (?1, ?2, (SELECT COALESCE(MAX(used), 0) + 1 FROM file_roots))
         ON CONFLICT (folder_key) DO UPDATE SET path = excluded.path, used = excluded.used",
        params![hub_platform::dir_key(path), path.to_string_lossy()],
    )?;
    tx.execute(
        "DELETE FROM file_roots WHERE folder_key NOT IN (
             SELECT folder_key FROM file_roots ORDER BY used DESC LIMIT ?1
         )",
        [KEPT],
    )?;
    tx.commit()
}

/// The folders' paths, the most recent first.
fn entries(conn: &Connection) -> rusqlite::Result<Vec<String>> {
    conn.prepare("SELECT path FROM file_roots ORDER BY used DESC")?
        .query_map([], |r| r.get(0))?
        .collect()
}

/// What [`moved`] needs; the jobs have no [`FilesState`] to take it from.
#[derive(Clone)]
pub(crate) struct Deps {
    pub db: Db,
    pub home: Option<PathBuf>,
    pub log: Log,
}

/// Gives the listed folders at or under a `from` of `moves` (pairs of `from` and `to`) their new
/// path, in the place they have. Each is looked at by itself, as a move may have left some
/// behind. A list that cannot be updated is only logged: the rename or move itself was done.
pub(crate) async fn moved(deps: &Deps, moves: Vec<(PathBuf, PathBuf)>) {
    if let Err(e) = follow(deps, moves).await {
        deps.log
            .error(&format!("update the root folders after a move: {e}"));
    }
}

async fn follow(deps: &Deps, moves: Vec<(PathBuf, PathBuf)>) -> Result<(), String> {
    if moves.iter().all(|(from, to)| from == to) {
        return Ok(());
    }
    let rows = deps.db.call(|conn| rows(conn)).await?;
    // Not in `Db::call`: a lost network drive would hold up everything that uses the database.
    let changes = tokio::task::spawn_blocking(move || {
        rows.into_iter()
            .filter_map(|row| new_path(Path::new(&row.path), &moves).map(|to| (row, to)))
            .collect::<Vec<_>>()
    })
    .await
    .map_err(|e| e.to_string())?;
    if changes.is_empty() {
        return Ok(());
    }
    let home = deps.home.as_deref().map(hub_platform::dir_key);
    deps.db
        .call(move |conn| replace(conn, &changes, home.as_deref()))
        .await
}

/// Where the listed folder `path` is now, or `None` when it keeps its path.
fn new_path(path: &Path, moves: &[(PathBuf, PathBuf)]) -> Option<PathBuf> {
    // From `path` up, so the longest `from` is the one found.
    let (above, from, to) = path.ancestors().find_map(|above| {
        let key = hub_platform::dir_key(above);
        let (from, to) = moves
            .iter()
            .find(|(from, _)| hub_platform::dir_key(from) == key)?;
        Some((above, from, to))
    })?;
    let rest = path.strip_prefix(above).ok()?;
    // Joining an empty path would add a separator.
    let new = if rest.as_os_str().is_empty() {
        to.clone()
    } else {
        to.join(rest)
    };
    if hub_platform::dir_key(from) == hub_platform::dir_key(to) {
        return (from != to).then_some(new);
    }
    (is_gone(path) && fs::metadata(&new).is_ok_and(|m| m.is_dir())).then_some(new)
}

/// Whether nothing is at `path`; one that cannot be looked at may still be there.
fn is_gone(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .is_err_and(|e| matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory))
}

struct Row {
    key: String,
    path: String,
    used: i64,
}

fn rows(conn: &Connection) -> rusqlite::Result<Vec<Row>> {
    conn.prepare("SELECT folder_key, path, used FROM file_roots")?
        .query_map([], |r| {
            Ok(Row {
                key: r.get(0)?,
                path: r.get(1)?,
                used: r.get(2)?,
            })
        })?
        .collect()
}

/// Gives each row its new path, unless the row changed since it was read. Of two that become one
/// folder the more recent stays, and the home folder (`home` is its key) is not kept.
fn replace(
    conn: &mut Connection,
    changes: &[(Row, PathBuf)],
    home: Option<&str>,
) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    // All out before any goes in: a new path may be the old one of another row.
    let mut taken = Vec::new();
    for (row, to) in changes {
        let n = tx.execute(
            "DELETE FROM file_roots WHERE folder_key = ?1 AND path = ?2 AND used = ?3",
            params![row.key, row.path, row.used],
        )?;
        if n > 0 {
            taken.push((row.used, to));
        }
    }
    for (used, to) in taken {
        let key = hub_platform::dir_key(to);
        if home == Some(key.as_str()) {
            continue;
        }
        tx.execute(
            "INSERT INTO file_roots (folder_key, path, used) VALUES (?1, ?2, ?3)
             ON CONFLICT (folder_key) DO UPDATE SET path = excluded.path, used = excluded.used
             WHERE excluded.used > file_roots.used",
            params![key, to.to_string_lossy(), used],
        )?;
    }
    tx.commit()
}

#[cfg(test)]
mod tests;
