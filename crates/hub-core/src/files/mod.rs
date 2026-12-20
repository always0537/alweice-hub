//! `/api/files/*` (PRD-37): reading this machine's files for the web app's file panel.
//!
//! Every route here reads for a browser only ([`allow_read`]): a sign-in cookie, or the token
//! together with the marker another hub adds when it forwards a browser's request
//! (ADR-37-3). Answers, errors included, are never cached: what is in a file stays out of the
//! browser's HTTP cache.

pub(crate) mod list;
mod stat;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::http::{HeaderMap, HeaderValue, header};
use tower_http::set_header::SetResponseHeaderLayer;

use crate::auth::Auth;
use crate::error::ApiError;
use crate::server::AppState;
use list::ListError;

/// The header another hub adds to a browser's request it forwards here. Anyone can add it, so it
/// only keeps a script that copies the web app's requests from reading files with the token; a
/// program that can read the token file can read the disk anyway.
pub(crate) const VIA_HEADER: &str = "x-alweice-via";
pub(crate) const VIA_BROWSER: &str = "browser";

/// What the routes keep between requests.
#[derive(Default)]
pub(crate) struct Files {}

pub(crate) fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route(list::LIST_PATH, axum::routing::get(list::list))
        .route(stat::STAT_PATH, axum::routing::post(stat::stat))
        .layer(SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-store"),
        ))
}

/// Whether the request may read files: a browser's (its cookie), or one another hub forwarded
/// for a browser (the token and exactly one `x-alweice-via: browser`).
pub(crate) fn allow_read(auth: Option<&Auth>, headers: &HeaderMap) -> Result<(), ApiError> {
    match auth {
        Some(Auth::Cookie { .. }) => Ok(()),
        Some(Auth::Bearer) => {
            let mut via = headers.get_all(VIA_HEADER).iter();
            match (via.next(), via.next()) {
                (Some(v), None) if v.as_bytes() == VIA_BROWSER.as_bytes() => Ok(()),
                _ => Err(ApiError::browser_only()),
            }
        }
        None => Err(ApiError::browser_only()),
    }
}

/// `raw` as the one spelling of an absolute path (`~` is `home`); an empty or relative one is
/// `400 DIR_NOT_ABSOLUTE`.
pub(crate) fn normalize_path(raw: &str, home: &Path) -> Result<PathBuf, ApiError> {
    hub_platform::normalize_dir(raw, home).map_err(|_| ListError::NotAbsolute.into_api())
}

/// `time` as milliseconds since 1970; 0 when it is unknown or earlier.
pub(crate) fn millis(time: std::io::Result<SystemTime>) -> i64 {
    time.ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

/// A query parameter that must be a whole number of at least 0, `default` when left out.
pub(crate) fn count_param(raw: Option<&str>, default: u64) -> Result<u64, ApiError> {
    match raw {
        None => Ok(default),
        Some(s) if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) => s
            .parse()
            .map_err(|_| ApiError::bad_request(format!("Not a number: {s}"))),
        Some(s) => Err(ApiError::bad_request(format!("Not a number: {s}"))),
    }
}

#[cfg(test)]
mod tests;
