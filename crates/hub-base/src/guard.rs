//! The checks every request passes before routing, in this order: Host, method, Origin,
//! Content-Type (then the body limit and sign-in, see `web`).
//!
//! Listening on 127.0.0.1 is not enough. A site that points its own name at 127.0.0.1 (DNS
//! rebinding) is same-origin with the core, so only `127.0.0.1:<port>`, `localhost:<port>` and
//! the origins listed in `proxy-origins` (the user's own reverse proxies on this machine, set
//! only from the terminal) are accepted as Host. Pages on other sites can send requests without
//! reading the answers; browsers always send `Origin` on such non-GET requests, and requiring
//! `application/json` forces a CORS preflight, which `OPTIONS` → 405 refuses. A streamed upload
//! or a save has another type ([`is_upload_request`]): its `X-Alweice-Upload` header forces the
//! same preflight (ADR-38-3).

use axum::extract::{Request, State};
use axum::http::{HeaderMap, Method, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::auth::AuthState;
use crate::config::ProxyOrigin;
use crate::error::ApiError;
use crate::paths::{PathRules, raw_rest};

/// The header a streamed upload carries instead of a JSON `Content-Type`.
pub const UPLOAD_HEADER: &str = "x-alweice-upload";

/// `/api` and everything under `/api/`.
pub fn is_api_path(path: &str) -> bool {
    path == "/api" || path.starts_with("/api/")
}

/// GET and HEAD change nothing; every other method counts as non-GET.
pub fn is_safe_method(method: &Method) -> bool {
    method == Method::GET || method == Method::HEAD
}

/// `127.0.0.1:<port>` or `localhost:<port>`, or exactly the name and port of one of `proxies`
/// (`name` alone when the port is its scheme's default), ignoring case. Only whole names match:
/// not a subdomain, not a name that merely starts or ends the same.
pub fn host_allowed(host: Option<&str>, port: u16, proxies: &[ProxyOrigin]) -> bool {
    let Some(host) = host else {
        return false;
    };
    let host = host.to_ascii_lowercase();
    host == format!("127.0.0.1:{port}")
        || host == format!("localhost:{port}")
        || proxies.iter().any(|p| {
            host == format!("{}:{}", p.host(), p.port())
                || (p.port() == p.scheme().default_port() && host == p.host())
        })
}

/// `http://127.0.0.1:<port>` or `http://localhost:<port>`, ignoring case, or an origin equal to
/// one of `proxies` (scheme, name and port).
pub fn origin_allowed(origin: &str, port: u16, proxies: &[ProxyOrigin]) -> bool {
    let lower = origin.to_ascii_lowercase();
    lower == format!("http://127.0.0.1:{port}")
        || lower == format!("http://localhost:{port}")
        || ProxyOrigin::parse(origin).is_ok_and(|o| proxies.contains(&o))
}

/// The media type is `application/json`; parameters such as `charset` are ignored.
pub fn is_json_content_type(value: Option<&str>) -> bool {
    value.is_some_and(|v| {
        v.split(';')
            .next()
            .is_some_and(|media| media.trim().eq_ignore_ascii_case("application/json"))
    })
}

/// A streamed upload (ADR-38-3): a `PUT` to a path `rules` says takes one, here or on another
/// machine (`/api/machines/<id>/api/...`), with exactly one `X-Alweice-Upload: 1`. It needs no JSON
/// `Content-Type` and is not held to the body limit; a route that needs one limits what it reads
/// itself.
pub fn is_upload_request(
    rules: &PathRules,
    method: &Method,
    path: &str,
    headers: &HeaderMap,
) -> bool {
    let mut marks = headers.get_all(UPLOAD_HEADER).iter();
    let marked = matches!((marks.next(), marks.next()), (Some(v), None) if v.as_bytes() == b"1");
    // `/api/machines//api/...` names no machine.
    let forwarded = || {
        raw_rest(path).is_some_and(|rest| {
            !path.starts_with("/api/machines//") && rules.is_upload(&format!("/api/{rest}"), true)
        })
    };
    method == Method::PUT && marked && (rules.is_upload(path, false) || forwarded())
}

fn header_str(headers: &HeaderMap, name: header::HeaderName) -> Option<&str> {
    // A value that is not visible ASCII counts as a value that does not match.
    headers.get(name).map(|v| v.to_str().unwrap_or("\u{0}"))
}

/// The `Origin` rule shared by non-GET API requests and WebSocket upgrades: when the header is
/// present it must be the core's own origin or exactly one of `proxies`. The CLI sends no
/// `Origin`.
pub fn check_origin(
    headers: &HeaderMap,
    port: u16,
    proxies: &[ProxyOrigin],
) -> Result<(), ApiError> {
    match header_str(headers, header::ORIGIN) {
        Some(origin) if !origin_allowed(origin, port, proxies) => Err(ApiError::cross_site()),
        _ => Ok(()),
    }
}

/// Every check that does not need the body or the database, in order.
pub fn check_request(
    rules: &PathRules,
    method: &Method,
    path: &str,
    headers: &HeaderMap,
    port: u16,
    proxies: &[ProxyOrigin],
) -> Result<(), ApiError> {
    if !host_allowed(header_str(headers, header::HOST), port, proxies) {
        return Err(ApiError::bad_host());
    }
    if method == Method::OPTIONS {
        return Err(ApiError::method_not_allowed());
    }
    if is_api_path(path) && !is_safe_method(method) {
        check_origin(headers, port, proxies)?;
        if !is_upload_request(rules, method, path, headers)
            && !is_json_content_type(header_str(headers, header::CONTENT_TYPE))
        {
            return Err(ApiError::unsupported_media_type());
        }
    } else if is_api_path(path) && headers.contains_key(header::UPGRADE) {
        // A WebSocket upgrade is a GET, but a page on another site may open one and read what
        // it sends: browsers always send `Origin` with it.
        check_origin(headers, port, proxies)?;
    }
    Ok(())
}

pub(crate) async fn middleware(
    State((auth, rules)): State<(AuthState, PathRules)>,
    req: Request,
    next: Next,
) -> Response {
    match check_request(
        &rules,
        req.method(),
        req.uri().path(),
        req.headers(),
        auth.port,
        &auth.config.proxy_origins,
    ) {
        Ok(()) => next.run(req).await,
        Err(e) => e.into_response(),
    }
}
