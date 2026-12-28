//! `POST /api/files/delete` (I7): items into the trash, or, once the user said so, gone for good.

use std::fs;
use std::path::{Path, PathBuf};

use axum::body::Bytes;
use axum::extract::State;
use axum::extract::rejection::BytesRejection;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use hub_base::auth::Auth;
use hub_base::error::ApiError;
use serde_json::{Value, json};

use super::{Reason, remove_item, string_list};
use crate::FilesState;
use crate::manage::errors::{ItemCode, ItemError};
use crate::manage::protect::{Protected, protected};

pub(crate) const DELETE_PATH: &str = "/api/files/delete";

/// `POST /api/files/delete` with `{"paths": [...], "forever": false}`: `200 {"items": [...]}`,
/// one per path in the same order, each `{"path", "trashId"}` (forever: `{"path"}`) or
/// `{"path", "error"}`.
pub(crate) async fn delete(
    State(state): State<FilesState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    match run(&state, auth.as_deref(), &headers, body).await {
        Ok(items) => Json(json!({ "items": items })).into_response(),
        Err(e) => e.into_response(),
    }
}

async fn run(
    state: &FilesState,
    auth: Option<&Auth>,
    headers: &HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Result<Vec<Value>, ApiError> {
    hub_base::auth::allow_browser(auth, headers)?;
    let body = hub_base::body::object(body)?;
    let raw = string_list(&body, "paths")?;
    let forever = match body.get("forever") {
        None => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(ApiError::bad_request("\"forever\" must be true or false.")),
    };
    let Some(home) = state.config.home.clone() else {
        return Err(state.internal("delete items", hub_platform::NO_HOME_MESSAGE));
    };
    let paths = raw
        .iter()
        .map(|p| crate::normalize_path(p, &home))
        .collect::<Result<Vec<_>, _>>()?;
    if forever {
        let protected = protected(state).await?;
        return tokio::task::spawn_blocking(move || {
            paths
                .iter()
                .map(|path| match delete_forever(&protected, path) {
                    Ok(()) => json!({ "path": path.to_string_lossy() }),
                    Err(e) => json!({ "path": path.to_string_lossy(), "error": e.to_json() }),
                })
                .collect()
        })
        .await
        .map_err(|e| state.internal("delete items", e));
    }
    let mut items = Vec::with_capacity(paths.len());
    for path in paths {
        items.push(into_trash(state, path).await);
    }
    Ok(items)
}

async fn into_trash(state: &FilesState, path: PathBuf) -> Value {
    match state.files.trash.put(&path, Reason::Deleted).await {
        Ok(id) => json!({ "path": path.to_string_lossy(), "trashId": id }),
        Err(e) => json!({ "path": path.to_string_lossy(), "error": e.to_json() }),
    }
}

fn delete_forever(protected: &Protected, path: &Path) -> Result<(), ItemError> {
    if let Some(lock) = protected.item_lock(path) {
        return Err(ItemError::new(ItemCode::PathLocked, lock.message()));
    }
    fs::symlink_metadata(path).map_err(|e| ItemError::from_io(&e))?;
    remove_item(path).map_err(|e| ItemError::from_io(&e))
}
