use std::path::Path;

use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::get;
use axum::{Extension, Json, Router};
use hub_base::auth::{Auth, allow_browser};
use hub_base::error::ApiError;
use serde::Deserialize;

use crate::FoldersState;
use crate::changes::Changes;

pub(crate) fn routes() -> Router<FoldersState> {
    Router::new().route("/api/git/changes", get(changes))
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
