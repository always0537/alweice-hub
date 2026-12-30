//! A sandboxed frame has an opaque origin and sends no cookie, so a token in the address
//! stands in for the sign-in.

use std::collections::HashMap;
use std::sync::Mutex;

use axum::body::{Body, Bytes};
use axum::extract::rejection::{BytesRejection, QueryRejection};
use axum::extract::{Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use futures_util::{Stream, StreamExt};
use hub_base::auth::Auth;
use hub_base::body::{object, string_field};
use hub_base::error::ApiError;
use hub_base::lock::browser_sign_in;
use serde::Deserialize;
use serde_json::json;
use tokio_util::io::ReaderStream;

use crate::FilesState;
use crate::manage::errors::{ItemCode, ItemError};
use crate::upload::{STOPPED, check_upload_headers, idle_limited};

pub(crate) const TOKEN_PATH: &str = "/api/files/view-token";
pub(crate) const RENEW_PATH: &str = "/api/files/view-token/renew";
pub(crate) const TEXT_PATH: &str = "/api/files/view-text";
pub(crate) const VIEW_ROOT: &str = "/files-view";
pub(crate) const VIEW_PREFIX: &str = "/files-view/";
pub(crate) const VIEW_ANY: &str = "/files-view/{*rest}";

const LOCAL: &str = "local";
pub(crate) const TOKEN_LIFE_SECS: i64 = 120;
pub(crate) const MAX_TOKENS: usize = 50;
const TOKEN_LEN: usize = 32;
const MAX_TEXT_BYTES: usize = 64 * 1024 * 1024;
pub(crate) const MAX_TEXTS_BYTES: usize = 128 * 1024 * 1024;

const NOT_FOUND: &str = "Not found.";
const EXPIRED: &str = "This preview has expired. Close and reopen the file.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathStyle {
    Windows,
    Linux,
}

impl PathStyle {
    pub fn of_os(os: &str) -> PathStyle {
        if os == "windows" {
            PathStyle::Windows
        } else {
            PathStyle::Linux
        }
    }

    fn here() -> PathStyle {
        match hub_platform::host_os() {
            hub_platform::HostOs::Windows => PathStyle::Windows,
            hub_platform::HostOs::Linux => PathStyle::Linux,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Grant {
    pub(crate) id_hash: String,
    pub(crate) machine: String,
    pub(crate) style: PathStyle,
    pub(crate) path: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotKept {
    Gone,
    Full,
}

struct Entry {
    grant: Grant,
    text: Option<Bytes>,
    issued_seq: u64,
    expires_at: i64,
}

#[derive(Default)]
struct Table {
    next_seq: u64,
    entries: HashMap<String, Entry>,
}

#[derive(Default)]
pub(crate) struct ViewTokens(Mutex<Table>);

impl ViewTokens {
    fn table(&self) -> std::sync::MutexGuard<'_, Table> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn issue(&self, grant: Grant, now: i64) -> String {
        let token = hub_base::ids::new_hex_id();
        let mut table = self.table();
        table.entries.retain(|_, e| e.expires_at > now);
        while table.entries.len() >= MAX_TOKENS {
            let Some(oldest) = table
                .entries
                .iter()
                .min_by_key(|(_, e)| e.issued_seq)
                .map(|(t, _)| t.clone())
            else {
                break;
            };
            table.entries.remove(&oldest);
        }
        let issued_seq = table.next_seq;
        table.next_seq += 1;
        table.entries.insert(
            token.clone(),
            Entry {
                grant,
                text: None,
                issued_seq,
                expires_at: now + TOKEN_LIFE_SECS,
            },
        );
        token
    }

    pub(crate) fn renew(&self, token: &str, id_hash: &str, now: i64) -> bool {
        let mut table = self.table();
        match table.entries.get_mut(token) {
            Some(e) if e.expires_at > now && e.grant.id_hash == id_hash => {
                e.expires_at = now + TOKEN_LIFE_SECS;
                true
            }
            _ => false,
        }
    }

    pub(crate) fn get(&self, token: &str, now: i64) -> Option<Grant> {
        self.table()
            .entries
            .get(token)
            .filter(|e| e.expires_at > now)
            .map(|e| e.grant.clone())
    }

    pub(crate) fn keep_text(
        &self,
        token: &str,
        id_hash: &str,
        text: Bytes,
        limit: usize,
        now: i64,
    ) -> Result<(), NotKept> {
        let mut table = self.table();
        table.entries.retain(|_, e| e.expires_at > now);
        let others: usize = table
            .entries
            .iter()
            .filter(|(t, _)| t.as_str() != token)
            .filter_map(|(_, e)| e.text.as_ref().map(Bytes::len))
            .sum();
        let entry = table
            .entries
            .get_mut(token)
            .filter(|e| e.grant.id_hash == id_hash)
            .ok_or(NotKept::Gone)?;
        if others.saturating_add(text.len()) > limit {
            return Err(NotKept::Full);
        }
        entry.text = Some(text);
        Ok(())
    }

    pub(crate) fn text(&self, token: &str, path: &str, now: i64) -> Option<Bytes> {
        self.table()
            .entries
            .get(token)
            .filter(|e| e.expires_at > now && e.grant.path == path)
            .and_then(|e| e.text.clone())
    }
}

fn keeps(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b':')
}

fn encode_segment(segment: &str, out: &mut String) {
    for b in segment.bytes() {
        if keeps(b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
}

fn address_rest(path: &str, style: PathStyle) -> String {
    let slashed = match style {
        PathStyle::Windows => path.replace('\\', "/"),
        PathStyle::Linux => path.to_string(),
    };
    let rest = slashed.strip_prefix('/').unwrap_or(&slashed);
    let mut out = String::with_capacity(rest.len());
    for (i, segment) in rest.split('/').enumerate() {
        if i > 0 {
            out.push('/');
        }
        encode_segment(segment, &mut out);
    }
    out
}

pub(crate) fn view_url(token: &str, path: &str, style: PathStyle) -> String {
    format!("{VIEW_PREFIX}{token}/{}", address_rest(path, style))
}

fn hex(b: u8) -> Option<u8> {
    char::from(b)
        .to_digit(16)
        .and_then(|d| u8::try_from(d).ok())
}

pub(crate) fn percent_decode(rest: &str) -> Option<String> {
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(hi) = bytes.get(i + 1).copied().and_then(hex)
            && let Some(lo) = bytes.get(i + 2).copied().and_then(hex)
        {
            out.push(hi << 4 | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

pub(crate) fn path_of(rest: &str, style: PathStyle) -> Option<String> {
    let decoded = percent_decode(rest)?;
    Some(match style {
        PathStyle::Linux => format!("/{decoded}"),
        PathStyle::Windows if decoded.starts_with('/') => format!("/{decoded}"),
        PathStyle::Windows => decoded,
    })
}

pub(crate) fn page_path(path: &str, style: PathStyle) -> String {
    path_of(&address_rest(path, style), style).unwrap_or_default()
}

fn view_token_gone() -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "VIEW_TOKEN_GONE",
        "This preview has expired.",
    )
}

/// A remote machine's path is left to it: this machine's rules may not read it (`C:\` on
/// Linux).
fn target(state: &FilesState, machine: &str, path: &str) -> Result<(String, PathStyle), Response> {
    if machine == LOCAL {
        let Some(home) = state.config.home.as_deref() else {
            return Err(state
                .internal("preview a file", hub_platform::NO_HOME_MESSAGE)
                .into_response());
        };
        let path = super::normalize_path(path, home).map_err(IntoResponse::into_response)?;
        return Ok((path.to_string_lossy().into_owned(), PathStyle::here()));
    }
    let style = state.remote.style_of(machine)?;
    Ok((path.to_string(), style))
}

pub(crate) async fn issue(
    State(state): State<FilesState>,
    auth: Option<Extension<Auth>>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let id_hash = match browser_sign_in(auth) {
        Ok(id_hash) => id_hash,
        Err(refused) => return refused,
    };
    let fields = object(body).and_then(|body| {
        let machine = string_field(&body, "machine")?.to_string();
        let path = string_field(&body, "path")?.to_string();
        Ok((machine, path))
    });
    let (machine, path) = match fields {
        Ok(fields) => fields,
        Err(e) => return e.into_response(),
    };
    let (path, style) = match target(&state, &machine, &path) {
        Ok(target) => target,
        Err(resp) => return resp,
    };
    let grant = Grant {
        id_hash,
        machine,
        style,
        path: page_path(&path, style),
    };
    let token = state
        .files
        .view_tokens
        .issue(grant, state.config.clock.now());
    let url = view_url(&token, &path, style);
    Json(json!({ "token": token, "url": url, "expiresIn": TOKEN_LIFE_SECS })).into_response()
}

pub(crate) async fn renew(
    State(state): State<FilesState>,
    auth: Option<Extension<Auth>>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let id_hash = match browser_sign_in(auth) {
        Ok(id_hash) => id_hash,
        Err(refused) => return refused,
    };
    let token = match object(body).and_then(|body| Ok(string_field(&body, "token")?.to_string())) {
        Ok(token) => token,
        Err(e) => return e.into_response(),
    };
    if state
        .files
        .view_tokens
        .renew(&token, &id_hash, state.config.clock.now())
    {
        StatusCode::NO_CONTENT.into_response()
    } else {
        view_token_gone().into_response()
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct TextQuery {
    token: String,
}

pub(crate) async fn put_text(
    State(state): State<FilesState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    query: Result<Query<TextQuery>, QueryRejection>,
    body: Body,
) -> Response {
    let id_hash = match browser_sign_in(auth) {
        Ok(id_hash) => id_hash,
        Err(refused) => return refused,
    };
    match take_text(&state, &id_hash, &headers, query, body).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => e.into_response(),
    }
}

async fn take_text(
    state: &FilesState,
    id_hash: &str,
    headers: &HeaderMap,
    query: Result<Query<TextQuery>, QueryRejection>,
    body: Body,
) -> Result<(), ApiError> {
    check_upload_headers(headers)?;
    let Ok(Query(TextQuery { token })) = query else {
        return Err(ApiError::bad_request("One \"token\" is needed."));
    };
    let tokens = &state.files.view_tokens;
    let clock = &state.config.clock;
    if tokens
        .get(&token, clock.now())
        .is_none_or(|grant| grant.id_hash != id_hash)
    {
        return Err(view_token_gone());
    }
    let data = idle_limited(
        body.into_data_stream(),
        state.base_hooks.upload_idle(),
        None,
    );
    let text = read_text(Box::pin(data), MAX_TEXT_BYTES).await?;
    tokens
        .keep_text(&token, id_hash, text, MAX_TEXTS_BYTES, clock.now())
        .map_err(|e| match e {
            NotKept::Gone => view_token_gone(),
            NotKept::Full => ItemError::new(
                ItemCode::DiskFull,
                "The previews open hold too much text already.",
            )
            .into_api(),
        })
}

pub async fn read_body(
    mut data: impl Stream<Item = std::io::Result<Bytes>> + Unpin,
    max: usize,
) -> Result<Bytes, ApiError> {
    let mut body = Vec::new();
    while let Some(chunk) = data.next().await {
        let chunk = chunk.map_err(|_| ApiError::new(StatusCode::BAD_REQUEST, "FAILED", STOPPED))?;
        if body.len() + chunk.len() > max {
            return Err(ApiError::payload_too_large());
        }
        body.extend_from_slice(&chunk);
    }
    // Boxed: spare capacity, which the limits do not count, would be kept with it.
    Ok(Bytes::from(body.into_boxed_slice()))
}

pub(crate) async fn read_text(
    data: impl Stream<Item = std::io::Result<Bytes>> + Unpin,
    max: usize,
) -> Result<Bytes, ApiError> {
    let text = read_body(data, max).await?;
    if std::str::from_utf8(&text).is_err() {
        return Err(ApiError::bad_request("The text is not UTF-8."));
    }
    Ok(text)
}

/// The sandbox gives the page an opaque origin, so its scripts cannot reach the hub and
/// `'self'` would not mean this host. Never add a CORS header: a page's scripts could then
/// read every file the token reaches.
fn csp(host: &str) -> String {
    format!(
        "sandbox allow-scripts allow-popups allow-popups-to-escape-sandbox; \
         default-src * data: blob: 'unsafe-inline' 'unsafe-eval'; \
         frame-ancestors http://{host} https://{host}"
    )
}

fn with_view_headers(mut resp: Response, headers: &HeaderMap) -> Response {
    let host = headers
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("");
    let policy = HeaderValue::from_str(&csp(host)).unwrap_or_else(|_| {
        HeaderValue::from_static("sandbox allow-scripts; frame-ancestors 'none'")
    });
    let h = resp.headers_mut();
    h.insert(header::CONTENT_SECURITY_POLICY, policy);
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

fn plain(status: StatusCode, text: &'static str) -> Response {
    (status, text).into_response()
}

pub(crate) async fn nothing(headers: HeaderMap) -> Response {
    with_view_headers(plain(StatusCode::NOT_FOUND, NOT_FOUND), &headers)
}

/// The path is cut from the address as sent: the router's is decoded, with `//` merged.
pub(crate) async fn view(State(state): State<FilesState>, req: Request) -> Response {
    let resp = read(&state, req.uri().path()).await;
    with_view_headers(resp, req.headers())
}

fn is_token(segment: &str) -> bool {
    segment.len() == TOKEN_LEN && segment.bytes().all(|b| b.is_ascii_alphanumeric())
}

async fn read(state: &FilesState, address: &str) -> Response {
    let Some((token, rest)) = address
        .strip_prefix(VIEW_PREFIX)
        .and_then(|after| after.split_once('/'))
        .filter(|(_, rest)| !rest.is_empty())
    else {
        return plain(StatusCode::NOT_FOUND, NOT_FOUND);
    };
    // A relative link that climbs above the token lands here with a path segment in its place.
    if !is_token(token) {
        return plain(StatusCode::NOT_FOUND, NOT_FOUND);
    }
    let now = state.config.clock.now();
    let Some(grant) = state.files.view_tokens.get(token, now) else {
        return plain(StatusCode::FORBIDDEN, EXPIRED);
    };
    let auth = &state.auth;
    if auth
        .locks
        .is_locked(&grant.id_hash, now, auth.lock_after_secs())
    {
        return plain(StatusCode::FORBIDDEN, EXPIRED);
    }
    match auth.sign_in_alive(&grant.id_hash).await {
        Ok(true) => {}
        Ok(false) => return plain(StatusCode::FORBIDDEN, EXPIRED),
        Err(e) => {
            state.log.error(&format!("Couldn't read a sign-in: {e}"));
            return plain(StatusCode::INTERNAL_SERVER_ERROR, "Something went wrong.");
        }
    }
    let Some(path) = path_of(rest, grant.style) else {
        return plain(StatusCode::NOT_FOUND, NOT_FOUND);
    };
    if let Some(text) = state.files.view_tokens.text(token, &path, now) {
        return page_of(text);
    }
    if grant.machine == LOCAL {
        read_here(state, &path).await
    } else {
        read_remote(state, &grant.machine, &path).await
    }
}

fn page_of(text: Bytes) -> Response {
    let headers = [
        (header::CONTENT_TYPE, "text/html; charset=utf-8"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    ];
    (headers, text).into_response()
}

fn query_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

async fn read_remote(state: &FilesState, id: &str, path: &str) -> Response {
    let mut extra = HeaderMap::new();
    extra.insert(
        hub_base::auth::VIA_HEADER,
        HeaderValue::from_static(hub_base::auth::VIA_BROWSER),
    );
    let rest = format!("files/raw?path={}", query_value(path));
    let mut resp = state.remote.get(id, &rest, extra).await;
    let h = resp.headers_mut();
    for name in [
        header::CONTENT_SECURITY_POLICY,
        header::CACHE_CONTROL,
        header::SET_COOKIE,
    ] {
        h.remove(name);
    }
    resp
}

async fn read_here(state: &FilesState, path: &str) -> Response {
    let Some(home) = state.config.home.as_deref() else {
        state.log.error(&format!(
            "Couldn't preview a file: {}",
            hub_platform::NO_HOME_MESSAGE
        ));
        return plain(StatusCode::INTERNAL_SERVER_ERROR, "Something went wrong.");
    };
    let Ok(path) = super::normalize_path(path, home) else {
        return plain(StatusCode::NOT_FOUND, NOT_FOUND);
    };
    let (file, meta) = match super::open_regular(&path).await {
        Ok(opened) => opened,
        Err(super::FileError::NotFound) => return plain(StatusCode::NOT_FOUND, NOT_FOUND),
        Err(super::FileError::NotAFile) => {
            return plain(StatusCode::BAD_REQUEST, "That is not a file.");
        }
        Err(super::FileError::Unreadable) => {
            return plain(StatusCode::BAD_REQUEST, "Cannot read this file.");
        }
    };
    let mut resp = Body::from_stream(ReaderStream::new(file)).into_response();
    let h = resp.headers_mut();
    h.insert(header::CONTENT_TYPE, super::content_type_for(&path));
    h.insert(header::CONTENT_LENGTH, HeaderValue::from(meta.len()));
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    resp
}

#[cfg(test)]
mod tests;
