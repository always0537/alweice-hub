//! `POST /api/files/mkdir` (I2): a new, empty folder.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::extract::rejection::BytesRejection;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde_json::json;

use super::errors::ItemError;
use super::names;
use super::protect::{Protected, path_locked, protected};
use crate::auth::Auth;
use crate::error::ApiError;
use crate::files::list::ListError;
use crate::server::AppState;

pub(crate) const MKDIR_PATH: &str = "/api/files/mkdir";

/// `POST /api/files/mkdir` with `{"path": <folder>, "name": <new folder's name>}`: `200
/// {"path"}`. Sent twice, the second is `409 NAME_TAKEN`.
pub(crate) async fn mkdir(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    match run(&state, auth.as_deref(), &headers, body).await {
        Ok(path) => Json(json!({ "path": path.to_string_lossy() })).into_response(),
        Err(e) => e.into_response(),
    }
}

async fn run(
    state: &AppState,
    auth: Option<&Auth>,
    headers: &HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Result<PathBuf, ApiError> {
    crate::auth::allow_browser(auth, headers)?;
    let body = crate::body::object(body)?;
    let raw = crate::body::string_field(&body, "path")?;
    let name = crate::body::string_field(&body, "name")?.to_string();
    let Some(home) = state.config.home.clone() else {
        return Err(state.internal("create a folder", hub_platform::NO_HOME_MESSAGE));
    };
    let dir = crate::files::normalize_path(raw, &home)?;
    names::check(hub_platform::host_os(), &name).map_err(|e| e.into_api(&name))?;
    let protected = protected(state).await?;
    tokio::task::spawn_blocking(move || create(&protected, &dir, &name))
        .await
        .map_err(|e| state.internal("create a folder", e))?
}

fn create(protected: &Protected, dir: &Path, name: &str) -> Result<PathBuf, ApiError> {
    if let Some(lock) = protected.inside_lock_kind(dir) {
        return Err(path_locked(lock));
    }
    // Asked first on every system: what `create_dir` says of a missing or non-folder parent
    // differs between them.
    match fs::metadata(dir) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => return Err(ListError::NotADir.into_api()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(ListError::NotFound.into_api()),
        Err(e) => return Err(ItemError::from_io(&e).into_api()),
    }
    let made = dir.join(name);
    match fs::create_dir(&made) {
        Ok(()) => Ok(made),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(names::name_taken(name)),
        // The folder went away after it was looked at.
        Err(e) if e.kind() == io::ErrorKind::NotFound => Err(ListError::NotFound.into_api()),
        Err(e) => Err(ItemError::from_io(&e).into_api()),
    }
}
