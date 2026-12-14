//! `/api/machines/{id}/api/<rest>`: a request for a remote machine's hub, passed on as is to its
//! `/api/<rest>` through the forward (DESIGN-33 I4). This core's own sign-in gate has let it
//! through; what goes out carries the remote token instead of anything of this core's (cookie,
//! token, `Origin`), and what comes back carries no cookie of the remote's.
//!
//! The routes that only make sense for this core (its events, stopping it, signing in, the
//! browser's devices) are not passed on: [`is_forwarded`].

use std::sync::Arc;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::rejection::PathRejection;
use axum::extract::{Path, Request, State};
use axum::http::header::{self, HeaderMap, HeaderName, HeaderValue};
use axum::response::{IntoResponse, Response};
use axum::routing::any;

use super::Route;
use crate::error::ApiError;
use crate::server::{AppState, BODY_LIMIT};

#[cfg(test)]
mod tests;

pub const FORWARD_PATH: &str = "/api/machines/{id}/api/{*rest}";

pub(crate) fn routes() -> Router<Arc<AppState>> {
    Router::new().route(FORWARD_PATH, any(forward))
}

/// `rest` itself, or `rest` followed by `/…`.
fn under(rest: &str, prefix: &str) -> bool {
    rest.strip_prefix(prefix)
        .is_some_and(|after| after.is_empty() || after.starts_with('/'))
}

/// Whether the remote's `/api/<rest>` is passed on. Not: `events` (this core relays them),
/// `hub/stop`, `auth/*`, `activity`, `lock`, `unlock*`, `devices*`, `passkey/*`, `push/*` (this
/// browser's sign-in, lock, devices and pushes are this core's), nor a path with a `.` or `..`
/// segment, which could name one of those once resolved.
pub(crate) fn is_forwarded(rest: &str) -> bool {
    if rest.split('/').any(|s| s == "." || s == "..") {
        return false;
    }
    let refused = [
        "events", "hub/stop", "auth", "activity", "lock", "passkey", "push",
    ];
    !(refused.iter().any(|p| under(rest, p))
        || rest.starts_with("unlock")
        || rest.starts_with("devices"))
}

/// Never passed on in either direction: they are about one connection, not the request.
const HOP_BY_HOP: [HeaderName; 8] = [
    header::CONNECTION,
    HeaderName::from_static("keep-alive"),
    header::PROXY_AUTHENTICATE,
    header::PROXY_AUTHORIZATION,
    header::TE,
    header::TRAILER,
    header::TRANSFER_ENCODING,
    header::UPGRADE,
];

/// `headers` without the hop-by-hop ones, those `Connection` names included, and `drop`.
fn without(headers: &HeaderMap, drop: &[HeaderName]) -> HeaderMap {
    let named: Vec<HeaderName> = headers
        .get_all(header::CONNECTION)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .filter_map(|name| HeaderName::from_bytes(name.trim().as_bytes()).ok())
        .collect();
    let mut out = HeaderMap::new();
    for (name, value) in headers {
        if HOP_BY_HOP.contains(name) || named.contains(name) || drop.contains(name) {
            continue;
        }
        out.append(name.clone(), value.clone());
    }
    out
}

/// The headers sent to the remote hub: the browser's (or CLI's) without this core's sign-in,
/// `Origin`, `Referer` and the hop-by-hop ones, with the remote's `Host` and token. The body is
/// sent whole, so its length is the client library's to set.
pub(crate) fn request_headers(incoming: &HeaderMap, host: &str, token: &str) -> HeaderMap {
    let mut out = without(
        incoming,
        &[
            header::COOKIE,
            header::AUTHORIZATION,
            header::ORIGIN,
            header::REFERER,
            header::HOST,
            header::CONTENT_LENGTH,
        ],
    );
    if let Ok(host) = HeaderValue::from_str(host) {
        out.insert(header::HOST, host);
    }
    if let Ok(bearer) = HeaderValue::from_str(&format!("Bearer {token}")) {
        out.insert(header::AUTHORIZATION, bearer);
    }
    out
}

/// The headers given back: the remote's without its cookies and the hop-by-hop ones.
pub(crate) fn response_headers(incoming: &HeaderMap) -> HeaderMap {
    without(incoming, &[header::SET_COOKIE])
}

/// `<rest>` as the client sent it (not decoded): `/api/machines/<id>/api/<rest>`.
fn raw_rest(path: &str) -> Option<&str> {
    let after = path.strip_prefix("/api/machines/")?;
    let (_, rest) = after.split_once('/')?;
    rest.strip_prefix("api/")
}

async fn forward(
    State(state): State<Arc<AppState>>,
    path: Result<Path<(String, String)>, PathRejection>,
    req: Request,
) -> Response {
    let Ok(Path((id, rest))) = path else {
        return ApiError::not_found().into_response();
    };
    let Some(raw) = raw_rest(req.uri().path()).map(str::to_string) else {
        return ApiError::not_found().into_response();
    };
    // Both: the remote routes on the path as sent, and a decoded one must not slip through.
    if !is_forwarded(&rest) || !is_forwarded(&raw) {
        return ApiError::not_forwarded().into_response();
    }
    if state.machines.get(&id).is_none() {
        return ApiError::machine_not_found().into_response();
    }
    let (base, host, token) = match state.machines.route(&id) {
        Route::Up { base, host, token } => (base, host, token),
        Route::Offline => return ApiError::machine_offline().into_response(),
        Route::Incompatible => return ApiError::machine_incompatible().into_response(),
    };
    let (parts, body) = req.into_parts();
    // Whole, so the request could be sent again; the body limit layer bounds it.
    let body = match axum::body::to_bytes(body, BODY_LIMIT).await {
        Ok(body) => body,
        Err(_) => return ApiError::payload_too_large().into_response(),
    };
    let query = parts
        .uri
        .query()
        .map(|q| format!("?{q}"))
        .unwrap_or_default();
    let url = format!("{base}/api/{raw}{query}");
    match send(
        &state,
        &parts.method,
        &url,
        &parts.headers,
        &host,
        &token,
        body,
    )
    .await
    {
        Ok(resp) => resp,
        Err(e) => e.into_response(),
    }
}

/// One try: the remote's answer with its body streamed, or why there is none.
async fn send(
    state: &AppState,
    method: &axum::http::Method,
    url: &str,
    headers: &HeaderMap,
    host: &str,
    token: &str,
    body: Bytes,
) -> Result<Response, ApiError> {
    let mut out = axum::http::Request::builder()
        .method(method.clone())
        .uri(url)
        .body(Body::from(body))
        .map_err(|_| ApiError::not_found())?;
    *out.headers_mut() = request_headers(headers, host, token);
    let resp = state
        .machines
        .http()
        .request(out)
        .await
        .map_err(|_| ApiError::machine_unreachable())?;
    let (parts, incoming) = resp.into_parts();
    let mut answer = Response::new(Body::new(incoming));
    *answer.status_mut() = parts.status;
    *answer.headers_mut() = response_headers(&parts.headers);
    Ok(answer)
}
