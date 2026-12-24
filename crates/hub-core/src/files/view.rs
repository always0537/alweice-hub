//! Html previews (PRD-37 I6, I7; ADR-37-2): the web app shows an html file in a sandboxed
//! iframe at `/files-view/<token>/<path>`, so the page's relative links load other files of the
//! same machine as they would opened straight from its disk. A sandboxed frame has an opaque
//! origin and sends no cookie, so the token stands in for the sign-in: it is short-lived, tied
//! to the device that asked for it, and only this core issues and checks it.
//!
//! The page itself can be shown as it is being edited (PRD-40 I3): the browser hands its text in
//! with `PUT /api/files/view-text`, and the token then reads that instead of the file. The text
//! lives with the token, in memory only; every other file is still read from the disk.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::body::{Body, Bytes};
use axum::extract::rejection::{BytesRejection, QueryRejection};
use axum::extract::{Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use futures_util::{Stream, StreamExt};
use serde::Deserialize;
use serde_json::json;
use tokio_util::io::ReaderStream;

use crate::auth::Auth;
use crate::body::{object, string_field};
use crate::error::ApiError;
use crate::files::manage::errors::{ItemCode, ItemError};
use crate::files::upload::{STOPPED, check_upload_headers, idle_limited};
use crate::lock::browser_sign_in;
use crate::machines::Route;
use crate::machines::forward::forward_get;
use crate::server::AppState;

pub(crate) const TOKEN_PATH: &str = "/api/files/view-token";
pub(crate) const RENEW_PATH: &str = "/api/files/view-token/renew";
pub(crate) const TEXT_PATH: &str = "/api/files/view-text";
/// `/files-view/{token}/{*path}`, matched by hand; with the two that the catch-all misses, every
/// address under `/files-view` lands here rather than on the web app's own page.
pub(crate) const VIEW_ROOT: &str = "/files-view";
pub(crate) const VIEW_PREFIX: &str = "/files-view/";
pub(crate) const VIEW_ANY: &str = "/files-view/{*rest}";

/// The machine that `"machine"` names when it is this one.
const LOCAL: &str = "local";
/// How long a token lives without being renewed, in seconds.
pub(crate) const TOKEN_LIFE_SECS: i64 = 120;
/// The most tokens alive at once, every device's together.
pub(crate) const MAX_TOKENS: usize = 50;
const TOKEN_LEN: usize = 32;
/// The most bytes one page's text may have.
const MAX_TEXT_BYTES: usize = 64 * 1024 * 1024;
/// The most bytes of text kept for previews, every token's together.
pub(crate) const MAX_TEXTS_BYTES: usize = 128 * 1024 * 1024;

const NOT_FOUND: &str = "Not found.";
const EXPIRED: &str = "This preview has expired. Close and reopen the file.";

/// How a machine spells its paths, from its os string.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PathStyle {
    Windows,
    Linux,
}

impl PathStyle {
    pub(crate) fn of_os(os: &str) -> PathStyle {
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

/// What a token lets its page read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Grant {
    /// The device it was issued to.
    pub(crate) id_hash: String,
    /// `local` or a machine id.
    pub(crate) machine: String,
    pub(crate) style: PathStyle,
    /// The page the token was asked for, spelled as [`path_of`] spells the address it is read
    /// at ([`page_path`]).
    pub(crate) path: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotKept {
    /// The token is gone, or was issued to another device.
    Gone,
    /// The texts would be more than the limit together.
    Full,
}

struct Entry {
    grant: Grant,
    /// What the page reads as instead of its file. Not in `Grant`, which every read clones.
    text: Option<Bytes>,
    /// Which was issued first: several can be issued within the same second.
    issued_seq: u64,
    expires_at: i64,
}

#[derive(Default)]
struct Table {
    next_seq: u64,
    entries: HashMap<String, Entry>,
}

/// The tokens alive, in memory only: a restarted core has none.
#[derive(Default)]
pub(crate) struct ViewTokens(Mutex<Table>);

impl ViewTokens {
    fn table(&self) -> std::sync::MutexGuard<'_, Table> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// A new token for `grant`, alive until `now + TOKEN_LIFE_SECS`. When there are already
    /// `MAX_TOKENS`, the one issued first is dropped.
    pub(crate) fn issue(&self, grant: Grant, now: i64) -> String {
        let token = crate::ids::new_hex_id();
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

    /// Gives `token` another `TOKEN_LIFE_SECS` from `now`; `false` when it is gone or was issued
    /// to another device.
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

    /// What `token` lets read, while it is alive.
    pub(crate) fn get(&self, token: &str, now: i64) -> Option<Grant> {
        self.table()
            .entries
            .get(token)
            .filter(|e| e.expires_at > now)
            .map(|e| e.grant.clone())
    }

    /// Makes `token`'s page read as `text`, in place of any text it had. The token lives no
    /// longer for it. When all the texts together would be more than `limit` bytes, nothing
    /// changes.
    pub(crate) fn keep_text(
        &self,
        token: &str,
        id_hash: &str,
        text: Bytes,
        limit: usize,
        now: i64,
    ) -> Result<(), NotKept> {
        let mut table = self.table();
        // Expired tokens stay until something clears them: their texts must not count.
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

    /// The text kept for `path` (as [`path_of`] spells it), when it is the page of `token`.
    pub(crate) fn text(&self, token: &str, path: &str, now: i64) -> Option<Bytes> {
        self.table()
            .entries
            .get(token)
            .filter(|e| e.expires_at > now && e.grant.path == path)
            .and_then(|e| e.text.clone())
    }
}

/// Bytes a path segment keeps as they are; `:` too, so `C:` reads as a drive.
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

/// What follows `/files-view/<token>/` in the address of `path` ([`view_url`]).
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

/// The address of `path` (as `style` spells it) under `token`: forward slashes, without the one
/// leading slash, each segment percent-encoded. `C:\a b` → `/files-view/<t>/C:/a%20b`,
/// `\\s\sh\x` → `/files-view/<t>//s/sh/x`, `/home/x` → `/files-view/<t>/home/x`.
pub(crate) fn view_url(token: &str, path: &str, style: PathStyle) -> String {
    format!("{VIEW_PREFIX}{token}/{}", address_rest(path, style))
}

fn hex(b: u8) -> Option<u8> {
    char::from(b)
        .to_digit(16)
        .and_then(|d| u8::try_from(d).ok())
}

/// `rest` percent-decoded; a `%` not followed by two hex digits stays as it is. `None` when the
/// bytes are not UTF-8.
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

/// The path that `rest` (what follows `/files-view/<token>/`, as sent) names on a machine that
/// spells paths as `style`; `None` when it does not decode.
pub(crate) fn path_of(rest: &str, style: PathStyle) -> Option<String> {
    let decoded = percent_decode(rest)?;
    Some(match style {
        PathStyle::Linux => format!("/{decoded}"),
        PathStyle::Windows if decoded.starts_with('/') => format!("/{decoded}"),
        PathStyle::Windows => decoded,
    })
}

/// `path` as [`path_of`] gives it back from its address, so the two compare equal: `C:\a` is
/// `C:/a` there.
pub(crate) fn page_path(path: &str, style: PathStyle) -> String {
    // Always decodes: the address was encoded from a `str`.
    path_of(&address_rest(path, style), style).unwrap_or_default()
}

fn view_token_gone() -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "VIEW_TOKEN_GONE",
        "This preview has expired.",
    )
}

/// `machine` and the path as it goes in the address, with how that machine spells paths. This
/// machine's paths are normalized here; a remote machine's are left to its own `files/raw`,
/// since this machine's rules may not read them (`C:\` on Linux).
fn target(state: &AppState, machine: &str, path: &str) -> Result<(String, PathStyle), Response> {
    if machine == LOCAL {
        let Some(home) = state.config.home.as_deref() else {
            return Err(state
                .internal("preview a file", hub_platform::NO_HOME_MESSAGE)
                .into_response());
        };
        let path = super::normalize_path(path, home).map_err(IntoResponse::into_response)?;
        return Ok((path.to_string_lossy().into_owned(), PathStyle::here()));
    }
    let id = machine.to_string();
    let Some(view) = state.machines.get(&id) else {
        return Err(ApiError::machine_not_found().into_response());
    };
    match state.machines.route(&id) {
        Route::Up { .. } => Ok((path.to_string(), PathStyle::of_os(&view.os))),
        Route::Offline => Err(ApiError::machine_offline().into_response()),
        Route::Incompatible => Err(ApiError::machine_incompatible().into_response()),
    }
}

/// `POST /api/files/view-token` with `{"machine", "path"}`: `{"token", "url", "expiresIn"}`.
/// Whether the file is there is found out when it is read.
pub(crate) async fn issue(
    State(state): State<Arc<AppState>>,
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

/// `POST /api/files/view-token/renew` with `{"token"}`: 204, or 404 `VIEW_TOKEN_GONE` when the
/// token is gone or this device did not ask for it.
pub(crate) async fn renew(
    State(state): State<Arc<AppState>>,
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

/// `PUT /api/files/view-text?token=…` with the headers of an upload and UTF-8 text as the body:
/// 204, and the token's page reads as that text from then on (an empty one too). Whatever is
/// refused leaves the text the page had.
pub(crate) async fn put_text(
    State(state): State<Arc<AppState>>,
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
    state: &AppState,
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
    // Before the body, so that nothing is read for a token that cannot take it; `keep_text`
    // checks again, since the token can go while the body comes in.
    if tokens
        .get(&token, clock.now())
        .is_none_or(|grant| grant.id_hash != id_hash)
    {
        return Err(view_token_gone());
    }
    let data = idle_limited(
        body.into_data_stream(),
        state.config.hooks.upload_idle(),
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

/// All of `data`, when it is at most `max` bytes.
pub(crate) async fn read_body(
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
    // Boxed, so that no spare capacity, which the limits do not count, is kept with it.
    Ok(Bytes::from(body.into_boxed_slice()))
}

/// [`read_body`], when it is UTF-8.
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

/// The policy of every `/files-view` answer, for a page framed by the web app at `host` (the
/// request's `Host`, which the guard has checked). The sandbox gives the page an origin of its
/// own, so its scripts cannot reach the hub; the schemes are named since `'self'` would mean
/// that opaque origin. No CORS header is ever added: with one, a page's scripts could read every
/// file the token reaches, which a page opened from disk cannot (ADR-37-2).
fn csp(host: &str) -> String {
    format!(
        "sandbox allow-scripts allow-popups allow-popups-to-escape-sandbox; \
         default-src * data: blob: 'unsafe-inline' 'unsafe-eval'; \
         frame-ancestors http://{host} https://{host}"
    )
}

/// `resp` with the headers every `/files-view` answer has, replacing any it had.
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

/// Plain text, not the API's JSON: the frame shows it as it is.
fn plain(status: StatusCode, text: &'static str) -> Response {
    (status, text).into_response()
}

/// `GET /files-view` and `GET /files-view/`.
pub(crate) async fn nothing(headers: HeaderMap) -> Response {
    with_view_headers(plain(StatusCode::NOT_FOUND, NOT_FOUND), &headers)
}

/// `GET /files-view/{token}/{*path}`: the file, read with the rights of the device the token
/// was issued to. The path is cut from the address as sent: the router's would have it decoded
/// and `//` merged.
pub(crate) async fn view(State(state): State<Arc<AppState>>, req: Request) -> Response {
    let resp = read(&state, req.uri().path()).await;
    with_view_headers(resp, req.headers())
}

fn is_token(segment: &str) -> bool {
    segment.len() == TOKEN_LEN && segment.bytes().all(|b| b.is_ascii_alphanumeric())
}

async fn read(state: &AppState, address: &str) -> Response {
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
    if state
        .locks
        .is_locked(&grant.id_hash, now, state.lock_after_secs())
    {
        return plain(StatusCode::FORBIDDEN, EXPIRED);
    }
    match state.sign_in_alive(&grant.id_hash).await {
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

/// Every byte but letters and digits percent-encoded, for a query value.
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

/// A file of machine `id`, from its `GET /api/files/raw` as a browser's read (ADR-37-3). The
/// remote's own policy and caching are for its address, not this one: they are replaced.
async fn read_remote(state: &AppState, id: &str, path: &str) -> Response {
    let mut extra = HeaderMap::new();
    extra.insert(
        crate::auth::VIA_HEADER,
        HeaderValue::from_static(crate::auth::VIA_BROWSER),
    );
    let rest = format!("files/raw?path={}", query_value(path));
    let mut resp = forward_get(state, &id.to_string(), &rest, extra).await;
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

/// A file of this machine, streamed, with the status codes of `GET /api/files/raw`.
async fn read_here(state: &AppState, path: &str) -> Response {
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
