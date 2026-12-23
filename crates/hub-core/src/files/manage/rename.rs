//! `POST /api/files/rename` (I3): a new name for one item, in the same folder.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::extract::rejection::BytesRejection;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde_json::json;

use super::Os;
use super::errors::ItemError;
use super::names;
use super::place::{PlaceError, place_no_replace};
use super::protect::{Protected, path_locked, protected};
use crate::auth::Auth;
use crate::error::ApiError;
use crate::files::roots;
use crate::server::AppState;

pub(crate) const RENAME_PATH: &str = "/api/files/rename";

/// `POST /api/files/rename` with `{"path": <item>, "name": <new name>}`: `200 {"path"}`. A link
/// is renamed itself (decision 26); a name already taken is `409 NAME_TAKEN` and nothing is
/// replaced.
pub(crate) async fn rename(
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
        return Err(state.internal("rename an item", hub_platform::NO_HOME_MESSAGE));
    };
    let path = crate::files::normalize_path(raw, &home)?;
    let os = hub_platform::host_os();
    names::check(os, &name).map_err(|e| e.into_api(&name))?;
    let protected = protected(state).await?;
    let deps = roots::Deps {
        db: state.db.clone(),
        home: Some(home),
        log: state.log.clone(),
    };
    // A task of its own: when the browser goes away this handler is dropped, while the rename
    // goes on, and the list of roots must still follow it.
    tokio::spawn(async move {
        let from = path.clone();
        let renamed =
            tokio::task::spawn_blocking(move || rename_item(&protected, os, &path, &name)).await?;
        if let Ok(to) = &renamed {
            roots::moved(&deps, vec![(from, to.clone())]).await;
        }
        Ok::<_, tokio::task::JoinError>(renamed)
    })
    .await
    .and_then(|r| r)
    .map_err(|e| state.internal("rename an item", e))?
}

fn rename_item(
    protected: &Protected,
    os: Os,
    path: &Path,
    name: &str,
) -> Result<PathBuf, ApiError> {
    if let Some(lock) = protected.item_lock(path) {
        return Err(path_locked(lock));
    }
    if let Err(e) = fs::symlink_metadata(path) {
        return Err(ItemError::from_io(&e).into_api());
    }
    // An item with a folder above it: one without is a drive root, which `item_lock` refused.
    let (Some(parent), Some(old)) = (path.parent(), path.file_name()) else {
        return Err(ItemError::gone().into_api());
    };
    let to = parent.join(name);
    if old.to_str() == Some(name) {
        return Ok(path.to_path_buf());
    }
    let only_case = old
        .to_str()
        .is_some_and(|old| old.to_lowercase() == name.to_lowercase());
    if os == Os::Windows && only_case {
        return rename_case(path, parent, &to, name);
    }
    place(path, &to, name)
}

fn place(from: &Path, to: &Path, name: &str) -> Result<PathBuf, ApiError> {
    match place_no_replace(from, to) {
        Ok(()) => Ok(to.to_path_buf()),
        Err(PlaceError::Exists) => Err(names::name_taken(name)),
        Err(PlaceError::Io(e)) => Err(ItemError::from_io(&e).into_api()),
    }
}

/// `readme.md` → `README.md` where case does not tell names apart: the new name is the old
/// item, so it goes by a name of its own first. When the second step fails it goes back.
fn rename_case(path: &Path, parent: &Path, to: &Path, name: &str) -> Result<PathBuf, ApiError> {
    let mut aside = std::ffi::OsString::from(".");
    aside.push(path.file_name().unwrap_or_default());
    aside.push(format!(".alweice-rename-{}", crate::ids::new_hex_id()));
    let aside = parent.join(aside);
    place(path, &aside, name)?;
    place(&aside, to, name).inspect_err(|_| {
        let _ = place_no_replace(&aside, path);
    })
}
