//! `PUT /api/attachments` keeps a picture and answers its id; `GET /api/attachments/{id}` gives
//! it back.

use std::io;

use axum::body::Body;
use axum::extract::rejection::PathRejection;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, put};
use axum::{Json, Router};
use hub_agent_base::session::picture_media_type;
use serde_json::json;

use super::{DIR, MAX_BYTES, store};
use crate::SessionsState;
use crate::errors::not_a_picture;
use hub_base::error::ApiError;
use hub_files::upload::{check_upload_mark, idle_limited};
use hub_files::view::read_body;

pub(crate) const UPLOAD_PATH: &str = "/api/attachments";
const PICTURE_PATH: &str = "/api/attachments/{id}";

/// The policy of a picture opened straight from its address; `machines::forward` puts it on a
/// remote machine's picture too.
pub(crate) const POLICY: HeaderValue = HeaderValue::from_static("sandbox; default-src 'none'");

pub(crate) fn routes() -> Router<SessionsState> {
    Router::new()
        .route(UPLOAD_PATH, put(upload))
        .route(PICTURE_PATH, get(picture))
}

async fn upload(State(state): State<SessionsState>, headers: HeaderMap, body: Body) -> Response {
    match keep(&state, &headers, body).await {
        Ok(id) => Json(json!({ "id": id })).into_response(),
        Err(e) => e.into_response(),
    }
}

async fn keep(state: &SessionsState, headers: &HeaderMap, body: Body) -> Result<String, ApiError> {
    const KEEPING: &str = "keep a picture";
    check_upload_mark(headers)?;
    let data = idle_limited(
        body.into_data_stream(),
        state.auth.hooks.upload_idle(),
        None,
    );
    let content = read_body(Box::pin(data), MAX_BYTES).await?;
    let dir = state.config.data_dir.join(DIR);
    tokio::task::spawn_blocking(move || store(&dir, &content))
        .await
        .map_err(|e| state.internal(KEEPING, e))?
        .map_err(|e| state.internal(KEEPING, e))?
        .ok_or_else(not_a_picture)
}

async fn picture(
    State(state): State<SessionsState>,
    id: Result<Path<String>, PathRejection>,
) -> Response {
    let Ok(Path(id)) = id else {
        return ApiError::not_found().into_response();
    };
    let Some(media_type) = picture_media_type(&id) else {
        return ApiError::not_found().into_response();
    };
    let content = match tokio::fs::read(state.config.data_dir.join(DIR).join(&id)).await {
        Ok(content) => content,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return ApiError::not_found().into_response();
        }
        Err(e) => return state.internal("read a picture", e).into_response(),
    };
    let mut resp = content.into_response();
    for (name, value) in [
        (header::CONTENT_TYPE, media_type),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::CACHE_CONTROL, "private, max-age=86400"),
    ] {
        resp.headers_mut()
            .insert(name, HeaderValue::from_static(value));
    }
    resp.headers_mut()
        .insert(header::CONTENT_SECURITY_POLICY, POLICY);
    resp
}
