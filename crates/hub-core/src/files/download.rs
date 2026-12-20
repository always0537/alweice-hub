//! `GET /api/files/download`: a file as it is on disk, under its own name.

use std::path::Path;
use std::sync::Arc;

use axum::Extension;
use axum::body::Body;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use tokio::io::AsyncReadExt;
use tokio_util::io::ReaderStream;

use super::FileError;
use crate::auth::Auth;
use crate::error::ApiError;
use crate::server::AppState;

pub(crate) const DOWNLOAD_PATH: &str = "/api/files/download";

#[derive(Deserialize)]
pub(crate) struct DownloadQuery {
    path: Option<String>,
}

/// `GET /api/files/download?path=<abs>`: the file's bytes as an attachment.
pub(crate) async fn download(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    query: Result<Query<DownloadQuery>, QueryRejection>,
) -> Response {
    if let Err(e) = super::allow_read(auth.as_deref(), &headers) {
        return e.into_response();
    }
    let Ok(Query(query)) = query else {
        return ApiError::bad_request("Bad query.").into_response();
    };
    let Some(home) = state.config.home.as_deref() else {
        return state
            .internal("download a file", hub_platform::NO_HOME_MESSAGE)
            .into_response();
    };
    let path = match super::normalize_path(query.path.as_deref().unwrap_or(""), home) {
        Ok(path) => path,
        Err(e) => return e.into_response(),
    };
    let meta = match tokio::fs::metadata(&path).await {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return FileError::NotFound.into_api().into_response();
        }
        Err(_) => return FileError::Unreadable.into_api().into_response(),
    };
    if !meta.is_file() {
        return FileError::NotAFile.into_api().into_response();
    }
    file(&path).await
}

async fn file(path: &Path) -> Response {
    let (file, meta) = match super::open_regular(path).await {
        Ok(opened) => opened,
        Err(e) => return e.into_api().into_response(),
    };
    let len = meta.len();
    // A file that grows while it is sent must not run past the length already promised.
    let mut resp = Body::from_stream(ReaderStream::new(file.take(len))).into_response();
    let h = resp.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    h.insert(header::CONTENT_LENGTH, HeaderValue::from(len));
    h.insert(header::CONTENT_DISPOSITION, disposition(&name_of(path)));
    resp
}

/// The name a download of `path` is saved under, without `.zip`: its last part, or for a root,
/// what [`root_name`] makes of it.
fn name_of(path: &Path) -> String {
    match path.file_name() {
        Some(name) => name.to_string_lossy().into_owned(),
        None => root_name(&path.to_string_lossy()),
    }
}

/// The name of a root, which has no last part: `/` is `root`, `C:\` is `C`, and `\\nas\docs\`
/// is `docs`.
pub(crate) fn root_name(path: &str) -> String {
    let last = path
        .split(['/', '\\'])
        .rfind(|part| !part.is_empty())
        .unwrap_or("");
    let last = last.strip_suffix(':').unwrap_or(last);
    if last.is_empty() {
        "root".to_string()
    } else {
        last.to_string()
    }
}

/// `attachment; filename*=UTF-8''<name>`: RFC 5987, so any name survives whatever the browser.
fn disposition(name: &str) -> HeaderValue {
    HeaderValue::from_str(&format!(
        "attachment; filename*=UTF-8''{}",
        encode_name(name)
    ))
    .unwrap_or_else(|_| HeaderValue::from_static("attachment"))
}

/// Every UTF-8 byte of `name` but `A-Z a-z 0-9 - . _ ~` as `%XX`.
pub(crate) fn encode_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests;
