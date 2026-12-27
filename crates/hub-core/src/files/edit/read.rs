//! `GET /api/files/edit`: a text file as the editor shows it, with what a save needs to know.

use std::fs::{self, File, Metadata, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::json;

use super::text::decode;
use super::{MAX_EDITED, MAX_OPEN, check_encoding};
use crate::auth::{Auth, allow_browser};
use crate::error::ApiError;
use crate::files::content::{ENCODING_SAMPLE, Kind, sniff};
use crate::files::manage::protect::{Protected, protected};
use crate::files::write::{hash, read_at_most, too_big};
use crate::files::{FileError, millis, normalize_path, open_regular};
use crate::server::AppState;

#[derive(Deserialize)]
pub(crate) struct ReadQuery {
    path: Option<String>,
    encoding: Option<String>,
    known: Option<String>,
    editing: Option<String>,
}

/// `GET /api/files/edit?path=<abs>[&encoding=<name>][&known=<hash>][&editing=1]`: the file's text
/// (as [`decode`] gives it), encoding, line end, SHA-256, and whether it can be written to. When
/// the hash is still `known`, no text comes and `encoding` is not looked at. `editing=1`: the file
/// is open in an editor already, so it may have grown to what a save takes.
pub(crate) async fn read(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    query: Result<Query<ReadQuery>, QueryRejection>,
) -> Response {
    run(&state, auth.as_deref(), &headers, query)
        .await
        .unwrap_or_else(IntoResponse::into_response)
}

async fn run(
    state: &AppState,
    auth: Option<&Auth>,
    headers: &HeaderMap,
    query: Result<Query<ReadQuery>, QueryRejection>,
) -> Result<Response, ApiError> {
    allow_browser(auth, headers)?;
    let Ok(Query(query)) = query else {
        return Err(ApiError::bad_request("Bad query."));
    };
    let limit = match query.editing.as_deref() {
        None => MAX_OPEN,
        Some("1") => MAX_EDITED,
        Some(_) => return Err(ApiError::bad_request("\"editing\" can only be 1.")),
    };
    if let Some(name) = &query.encoding {
        check_encoding(name)?;
    }
    let Some(home) = state.config.home.as_deref() else {
        return Err(state.internal("read a file to edit", hub_platform::NO_HOME_MESSAGE));
    };
    let path = normalize_path(query.path.as_deref().unwrap_or(""), home)?;
    let (file, meta) = open_regular(&path).await.map_err(FileError::into_api)?;
    if meta.len() > limit {
        return Err(too_big());
    }
    let opened = Opened {
        file: file.into_std().await,
        meta,
        path,
        limit,
        protected: protected(state).await?,
    };
    // The answer is made there too: a big file's text takes a while to turn into JSON.
    tokio::task::spawn_blocking(move || {
        answer(opened, query.encoding.as_deref(), query.known.as_deref())
    })
    .await
    .map_err(|e| state.internal("read a file to edit", e))?
}

struct Opened {
    file: File,
    meta: Metadata,
    path: PathBuf,
    limit: u64,
    protected: Protected,
}

fn answer(
    mut opened: Opened,
    encoding: Option<&str>,
    known: Option<&str>,
) -> Result<Response, ApiError> {
    let bytes = read_at_most(&mut opened.file, opened.limit)
        .map_err(|_| FileError::Unreadable.into_api())?
        .ok_or_else(too_big)?;
    drop(opened.file);
    let real = fs::canonicalize(&opened.path).unwrap_or_else(|_| opened.path.clone());
    let hash = hash(&bytes);
    let size = bytes.len();
    let mtime = millis(opened.meta.modified());
    let writable = is_writable(&real);
    let lock = opened.protected.inside_lock_kind(&real);
    if known == Some(hash.as_str()) {
        return Ok(Json(json!({
            "same": true,
            "hash": hash,
            "size": size,
            "mtime": mtime,
            "writable": writable,
            "lock": lock,
        }))
        .into_response());
    }
    let sample = &bytes[..size.min(ENCODING_SAMPLE)];
    if sniff(sample, sample.len() == size).0 == Kind::Binary {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "NOT_TEXT",
            "This is not a text file.",
        ));
    }
    let decoded = decode(&bytes, encoding);
    Ok(Json(json!({
        "path": opened.path.to_string_lossy(),
        "hash": hash,
        "size": size,
        "mtime": mtime,
        "encoding": decoded.encoding,
        "bom": decoded.bom,
        "eol": decoded.eol,
        "readable": decoded.readable,
        "writable": writable,
        "lock": lock,
        "text": decoded.text,
    }))
    .into_response())
}

/// Whether the regular file at `path` opens for writing; nothing is written. One another program
/// holds counts: that passes.
fn is_writable(path: &Path) -> bool {
    match OpenOptions::new().write(true).open(path) {
        Ok(_) => true,
        Err(e) => hub_platform::is_file_in_use(&e),
    }
}
