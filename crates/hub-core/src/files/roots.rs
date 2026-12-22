//! The folders made the root of the file panel (PRD-43), the 10 most recent of this machine, so
//! every browser gets the same list.

use std::path::Path;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::extract::rejection::BytesRejection;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use rusqlite::{Connection, params};
use serde_json::{Value, json};

use super::list::open_dir;
use crate::auth::Auth;
use crate::error::ApiError;
use crate::server::AppState;

pub(crate) const ROOTS_PATH: &str = "/api/files/roots";

/// How many folders are kept.
const KEPT: i64 = 10;

/// `GET /api/files/roots`: `{"folders": [{"path"}]}`, the most recent first. Whether they still
/// exist is deliberately not checked.
pub(crate) async fn list(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
) -> Response {
    if let Err(e) = super::allow_files(auth.as_deref(), &headers) {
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
    State(state): State<Arc<AppState>>,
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
    state: &AppState,
    auth: Option<&Auth>,
    headers: &HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Result<(), ApiError> {
    const DOING: &str = "record a root folder";
    super::allow_files(auth, headers)?;
    let body = crate::body::object(body)?;
    let raw = crate::body::string_field(&body, "path")?;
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

#[cfg(test)]
mod tests;
