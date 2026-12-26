//! A file's bytes: `GET /api/files/content` in pieces for the text view, with what kind of file
//! it is and its encoding; `GET /api/files/raw` whole, for images and the like.

use std::io::SeekFrom;
use std::path::PathBuf;
use std::sync::Arc;

use axum::Extension;
use axum::body::Body;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::{IntoResponse, Response};
use encoding_rs::{Encoding, UTF_16BE, UTF_16LE};
use serde::Deserialize;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio_util::io::ReaderStream;

use crate::auth::Auth;
use crate::error::ApiError;
use crate::server::AppState;

pub(crate) const CONTENT_PATH: &str = "/api/files/content";
pub(crate) const RAW_PATH: &str = "/api/files/raw";

/// The most one piece holds, and how much a request that does not say gets.
const MAX_LENGTH: u64 = 1024 * 1024;
/// How much of the start is looked at for a NUL byte, which makes the file binary.
const BINARY_SAMPLE: usize = 8 * 1024;
/// How much of the start the encoding is guessed from.
pub(crate) const ENCODING_SAMPLE: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Text,
    Binary,
}

/// What the start of a file says about it: binary, or text and its encoding (a WHATWG name in
/// lower case, as `TextDecoder` takes it). `whole`: `sample` is the whole file, so a character
/// cut off at its end is an error rather than the sample's edge.
pub(crate) fn sniff(sample: &[u8], whole: bool) -> (Kind, Option<String>) {
    let bom = Encoding::for_bom(sample).map(|(encoding, _)| encoding);
    let utf16 = bom.is_some_and(|e| e == UTF_16LE || e == UTF_16BE);
    // UTF-16 text is full of NUL bytes; only its byte order mark tells it from binary.
    if !utf16 && sample[..sample.len().min(BINARY_SAMPLE)].contains(&0) {
        return (Kind::Binary, None);
    }
    let encoding = match bom {
        Some(encoding) => encoding.name().to_ascii_lowercase(),
        None => guess_encoding(sample, whole),
    };
    (Kind::Text, Some(encoding))
}

fn guess_encoding(sample: &[u8], whole: bool) -> String {
    let utf8 = match std::str::from_utf8(sample) {
        Ok(_) => true,
        // `None`: the sample ends inside a character, which the rest of the file may finish.
        Err(e) => e.error_len().is_none() && !whole,
    };
    if utf8 {
        return "utf-8".to_string();
    }
    let mut detector = chardetng::EncodingDetector::new(chardetng::Iso2022JpDetection::Deny);
    detector.feed(sample, whole);
    detector
        .guess(None, chardetng::Utf8Detection::Deny)
        .name()
        .to_ascii_lowercase()
}

#[derive(Deserialize)]
pub(crate) struct ContentQuery {
    path: Option<String>,
    offset: Option<String>,
    length: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct RawQuery {
    path: Option<String>,
}

/// The file `raw` names, opened, with its metadata and normalized path; or the response to
/// send instead.
async fn open(
    state: &AppState,
    raw: Option<&str>,
) -> Result<(tokio::fs::File, std::fs::Metadata, PathBuf), Response> {
    let Some(home) = state.config.home.as_deref() else {
        return Err(state
            .internal("read a file", hub_platform::NO_HOME_MESSAGE)
            .into_response());
    };
    let path =
        super::normalize_path(raw.unwrap_or(""), home).map_err(IntoResponse::into_response)?;
    let (file, meta) = super::open_regular(&path)
        .await
        .map_err(|e| e.into_api().into_response())?;
    Ok((file, meta, path))
}

/// Reads from `file` until `buf` is full or the file ends; how much was read.
async fn read_up_to(file: &mut tokio::fs::File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match file.read(&mut buf[filled..]).await? {
            0 => break,
            n => filled += n,
        }
    }
    Ok(filled)
}

fn header_value(value: impl ToString) -> HeaderValue {
    HeaderValue::from_str(&value.to_string()).unwrap_or_else(|_| HeaderValue::from_static(""))
}

/// `GET /api/files/content?path=<abs>&offset=<bytes>&length=<bytes>`: up to `length` bytes
/// (at most 1 MiB) from `offset`, as they are on disk; the file's size and mtime in
/// `X-File-Size` and `X-File-Mtime`, and from offset 0 its kind and encoding.
pub(crate) async fn content(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    query: Result<Query<ContentQuery>, QueryRejection>,
) -> Response {
    if let Err(e) = crate::auth::allow_browser(auth.as_deref(), &headers) {
        return e.into_response();
    }
    let Ok(Query(query)) = query else {
        return ApiError::bad_request("Bad query.").into_response();
    };
    let range = super::count_param(query.offset.as_deref(), 0).and_then(|offset| {
        let length = super::count_param(query.length.as_deref(), MAX_LENGTH)?;
        Ok((offset, length.min(MAX_LENGTH)))
    });
    let (offset, length) = match range {
        Ok(range) => range,
        Err(e) => return e.into_response(),
    };
    let (mut file, meta, _) = match open(&state, query.path.as_deref()).await {
        Ok(opened) => opened,
        Err(resp) => return resp,
    };
    let size = meta.len();
    let mut out = HeaderMap::new();
    out.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    out.insert("x-file-size", header_value(size));
    out.insert("x-file-mtime", header_value(super::millis(meta.modified())));
    let read = async {
        if offset == 0 {
            let mut sample = vec![0; ENCODING_SAMPLE];
            let n = read_up_to(&mut file, &mut sample).await?;
            sample.truncate(n);
            let (kind, encoding) = sniff(&sample, n as u64 >= size);
            let kind = match kind {
                Kind::Text => "text",
                Kind::Binary => "binary",
            };
            out.insert("x-file-kind", HeaderValue::from_static(kind));
            if let Some(encoding) = encoding {
                out.insert("x-file-encoding", header_value(encoding));
            }
        }
        let want = length.min(size.saturating_sub(offset));
        let mut bytes = vec![0; usize::try_from(want).unwrap_or(0)];
        if !bytes.is_empty() {
            file.seek(SeekFrom::Start(offset)).await?;
            let n = read_up_to(&mut file, &mut bytes).await?;
            bytes.truncate(n);
        }
        std::io::Result::Ok(bytes)
    };
    match read.await {
        Ok(bytes) => (out, bytes).into_response(),
        Err(_) => super::FileError::Unreadable.into_api().into_response(),
    }
}

/// `GET /api/files/raw?path=<abs>`: the whole file, streamed, typed by its extension. Opened
/// straight from its address, a page or an svg must not run as the Hub's own: the policy makes
/// it a sandbox with an origin of its own, and lets it show only images from this host.
pub(crate) async fn raw(
    State(state): State<Arc<AppState>>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    query: Result<Query<RawQuery>, QueryRejection>,
) -> Response {
    if let Err(e) = crate::auth::allow_browser(auth.as_deref(), &headers) {
        return e.into_response();
    }
    let Ok(Query(query)) = query else {
        return ApiError::bad_request("Bad query.").into_response();
    };
    let (file, meta, path) = match open(&state, query.path.as_deref()).await {
        Ok(opened) => opened,
        Err(resp) => return resp,
    };
    let host = headers
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("");
    let mut resp = Body::from_stream(ReaderStream::new(file)).into_response();
    let h = resp.headers_mut();
    h.insert(header::CONTENT_TYPE, super::content_type_for(&path));
    h.insert(header::CONTENT_LENGTH, header_value(meta.len()));
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(header::CONTENT_SECURITY_POLICY, policy(host));
    resp
}

/// The policy of a raw file served under `host` (the request's `Host`, which the guard already
/// checked). A sandboxed page has an opaque origin, so the image sources name both schemes
/// instead of relying on `'self'`. `machines::forward` puts it on a remote machine's file too.
pub(crate) fn policy(host: &str) -> HeaderValue {
    HeaderValue::from_str(&csp(host))
        .unwrap_or_else(|_| HeaderValue::from_static("sandbox; default-src 'none'"))
}

fn csp(host: &str) -> String {
    format!(
        "sandbox; default-src 'none'; img-src http://{host} https://{host} data:; \
         style-src 'unsafe-inline'"
    )
}
