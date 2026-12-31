use std::path::Path;

use axum::body::Bytes;
use axum::extract::rejection::{BytesRejection, QueryRejection};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use hub_base::auth::{Auth, allow_browser};
use hub_base::body::{object, string_field};
use hub_base::error::ApiError;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::FoldersState;
use crate::changes::Changes;
use crate::diff::{Asked, Diff, GroupName, is_inside};

pub(crate) fn routes() -> Router<FoldersState> {
    Router::new()
        .route("/api/git/changes", get(changes))
        .route("/api/git/diff", get(diff))
        .route("/api/git/fetch", post(fetch))
}

fn bad_query(_: QueryRejection) -> ApiError {
    ApiError::bad_request("Bad query.")
}

fn not_followed() -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "FOLDER_NOT_FOLLOWED",
        "No session or terminal is in this folder.",
    )
}

async fn must_exist(folder: &Path) -> Result<(), ApiError> {
    if tokio::fs::metadata(folder).await.is_ok_and(|m| m.is_dir()) {
        return Ok(());
    }
    Err(ApiError::new(
        StatusCode::NOT_FOUND,
        "FOLDER_NOT_FOUND",
        "Folder not found.",
    ))
}

#[derive(Deserialize)]
struct ChangesQuery {
    folder: String,
}

async fn changes(
    State(state): State<FoldersState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    query: Result<Query<ChangesQuery>, QueryRejection>,
) -> Result<Json<Changes>, ApiError> {
    allow_browser(auth.as_deref(), &headers)?;
    let Query(ChangesQuery { folder }) = query.map_err(bad_query)?;
    let cwd = state.folders.followed(&folder).ok_or_else(not_followed)?;
    must_exist(&cwd).await?;
    Ok(Json(state.changes(&cwd).await?))
}

#[derive(Deserialize)]
struct DiffQuery {
    root: String,
    group: GroupName,
    path: String,
    from: Option<String>,
}

fn read_asked(query: DiffQuery) -> Result<(String, Asked), ApiError> {
    let from = query.from.filter(|from| !from.is_empty());
    if ![Some(&query.path), from.as_ref()]
        .into_iter()
        .flatten()
        .all(|path| is_inside(path))
    {
        return Err(ApiError::bad_request("The path must be inside the folder."));
    }
    let asked = Asked {
        group: query.group,
        path: query.path,
    };
    Ok((query.root, asked))
}

async fn diff(
    State(state): State<FoldersState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    query: Result<Query<DiffQuery>, QueryRejection>,
) -> Result<Json<Diff>, ApiError> {
    allow_browser(auth.as_deref(), &headers)?;
    let Query(query) = query.map_err(bad_query)?;
    let (root, asked) = read_asked(query)?;
    let root = state.followed_root(&root).await?.ok_or_else(not_followed)?;
    must_exist(&root).await?;
    Ok(Json(state.diff(root, &asked).await?))
}

async fn fetch(
    State(state): State<FoldersState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Result<Json<Value>, ApiError> {
    allow_browser(auth.as_deref(), &headers)?;
    let body = object(body)?;
    let folder = string_field(&body, "folder")?;
    let cwd = state.folders.followed(folder).ok_or_else(not_followed)?;
    must_exist(&cwd).await?;
    Ok(Json(json!({ "problem": state.fetch(&cwd).await? })))
}

#[cfg(test)]
mod tests;
