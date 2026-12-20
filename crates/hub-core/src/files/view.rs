//! Html previews (PRD-37 I6, I7; ADR-37-2): the web app shows an html file in a sandboxed
//! iframe at `/files-view/<token>/<path>`, so the page's relative links load other files of the
//! same machine as they would opened straight from its disk. A sandboxed frame has an opaque
//! origin and sends no cookie, so the token stands in for the sign-in: it is short-lived, tied
//! to the device that asked for it, and only this core issues and checks it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::extract::State;
use axum::extract::rejection::BytesRejection;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde_json::json;

use crate::auth::Auth;
use crate::body::{object, string_field};
use crate::error::ApiError;
use crate::lock::browser_sign_in;
use crate::machines::Route;
use crate::server::AppState;

pub(crate) const TOKEN_PATH: &str = "/api/files/view-token";
pub(crate) const RENEW_PATH: &str = "/api/files/view-token/renew";
pub(crate) const VIEW_PREFIX: &str = "/files-view/";

/// The machine that `"machine"` names when it is this one.
const LOCAL: &str = "local";
/// How long a token lives without being renewed, in seconds.
pub(crate) const TOKEN_LIFE_SECS: i64 = 120;
/// The most tokens alive at once, every device's together.
pub(crate) const MAX_TOKENS: usize = 50;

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
}

struct Entry {
    grant: Grant,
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
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn get(&self, token: &str, now: i64) -> Option<Grant> {
        self.table()
            .entries
            .get(token)
            .filter(|e| e.expires_at > now)
            .map(|e| e.grant.clone())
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

/// The address of `path` (as `style` spells it) under `token`: forward slashes, without the one
/// leading slash, each segment percent-encoded. `C:\a b` → `/files-view/<t>/C:/a%20b`,
/// `\\s\sh\x` → `/files-view/<t>//s/sh/x`, `/home/x` → `/files-view/<t>/home/x`.
pub(crate) fn view_url(token: &str, path: &str, style: PathStyle) -> String {
    let slashed = match style {
        PathStyle::Windows => path.replace('\\', "/"),
        PathStyle::Linux => path.to_string(),
    };
    let rest = slashed.strip_prefix('/').unwrap_or(&slashed);
    let mut url = format!("{VIEW_PREFIX}{token}/");
    for (i, segment) in rest.split('/').enumerate() {
        if i > 0 {
            url.push('/');
        }
        encode_segment(segment, &mut url);
    }
    url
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
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn path_of(rest: &str, style: PathStyle) -> Option<String> {
    let decoded = percent_decode(rest)?;
    Some(match style {
        PathStyle::Linux => format!("/{decoded}"),
        PathStyle::Windows if decoded.starts_with('/') => format!("/{decoded}"),
        PathStyle::Windows => decoded,
    })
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

#[cfg(test)]
mod tests;
