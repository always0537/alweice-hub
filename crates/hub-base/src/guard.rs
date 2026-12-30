//! A site can point its own name at 127.0.0.1 (DNS rebinding) and is then same-origin with the
//! core, so only known names are accepted as Host. Pages on other sites can send requests
//! without reading the answers: browsers always send `Origin` on such non-GET requests, and a
//! JSON type or the `X-Alweice-Upload` header forces a CORS preflight, which is refused.

use axum::extract::{Request, State};
use axum::http::{HeaderMap, Method, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::auth::AuthState;
use crate::config::ProxyOrigin;
use crate::error::ApiError;
use crate::paths::{PathRules, raw_rest};

pub const UPLOAD_HEADER: &str = "x-alweice-upload";

pub fn is_api_path(path: &str) -> bool {
    path == "/api" || path.starts_with("/api/")
}

pub fn is_safe_method(method: &Method) -> bool {
    method == Method::GET || method == Method::HEAD
}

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

pub fn origin_allowed(origin: &str, port: u16, proxies: &[ProxyOrigin]) -> bool {
    let lower = origin.to_ascii_lowercase();
    lower == format!("http://127.0.0.1:{port}")
        || lower == format!("http://localhost:{port}")
        || ProxyOrigin::parse(origin).is_ok_and(|o| proxies.contains(&o))
}

pub fn is_json_content_type(value: Option<&str>) -> bool {
    value.is_some_and(|v| {
        v.split(';')
            .next()
            .is_some_and(|media| media.trim().eq_ignore_ascii_case("application/json"))
    })
}

pub fn is_upload_request(
    rules: &PathRules,
    method: &Method,
    path: &str,
    headers: &HeaderMap,
) -> bool {
    let mut marks = headers.get_all(UPLOAD_HEADER).iter();
    let marked = matches!((marks.next(), marks.next()), (Some(v), None) if v.as_bytes() == b"1");
    let forwarded = || {
        raw_rest(path).is_some_and(|rest| {
            !path.starts_with("/api/machines//") && rules.is_upload(&format!("/api/{rest}"), true)
        })
    };
    method == Method::PUT && marked && (rules.is_upload(path, false) || forwarded())
}

fn header_str(headers: &HeaderMap, name: header::HeaderName) -> Option<&str> {
    headers.get(name).map(|v| v.to_str().unwrap_or("\u{0}"))
}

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
