//! The checks every request passes before routing, in this order: Host, method, Origin,
//! Content-Type (then the body limit and sign-in, see `server`).
//!
//! Listening on 127.0.0.1 is not enough. A site that points its own name at 127.0.0.1 (DNS
//! rebinding) is same-origin with the core, so only `127.0.0.1:<port>` and `localhost:<port>` are
//! accepted as Host. Pages on other sites can send requests without reading the answers; browsers
//! always send `Origin` on such non-GET requests, and requiring `application/json` forces a CORS
//! preflight, which `OPTIONS` → 405 refuses.

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::{HeaderMap, Method, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::error::ApiError;
use crate::server::AppState;

/// `/api` and everything under `/api/`.
pub fn is_api_path(path: &str) -> bool {
    path == "/api" || path.starts_with("/api/")
}

/// GET and HEAD change nothing; every other method counts as non-GET.
pub fn is_safe_method(method: &Method) -> bool {
    method == Method::GET || method == Method::HEAD
}

/// `127.0.0.1:<port>` or `localhost:<port>`, ignoring case.
pub fn host_allowed(host: Option<&str>, port: u16) -> bool {
    let Some(host) = host else {
        return false;
    };
    let host = host.to_ascii_lowercase();
    host == format!("127.0.0.1:{port}") || host == format!("localhost:{port}")
}

/// `http://127.0.0.1:<port>` or `http://localhost:<port>`, ignoring case.
pub fn origin_allowed(origin: &str, port: u16) -> bool {
    let origin = origin.to_ascii_lowercase();
    origin == format!("http://127.0.0.1:{port}") || origin == format!("http://localhost:{port}")
}

/// The media type is `application/json`; parameters such as `charset` are ignored.
pub fn is_json_content_type(value: Option<&str>) -> bool {
    value.is_some_and(|v| {
        v.split(';')
            .next()
            .is_some_and(|media| media.trim().eq_ignore_ascii_case("application/json"))
    })
}

fn header_str(headers: &HeaderMap, name: header::HeaderName) -> Option<&str> {
    // A value that is not visible ASCII counts as a value that does not match.
    headers.get(name).map(|v| v.to_str().unwrap_or("\u{0}"))
}

/// The `Origin` rule shared by non-GET API requests and WebSocket upgrades: when the header is
/// present it must be the core's own origin. The CLI sends no `Origin`.
pub fn check_origin(headers: &HeaderMap, port: u16) -> Result<(), ApiError> {
    match header_str(headers, header::ORIGIN) {
        Some(origin) if !origin_allowed(origin, port) => Err(ApiError::cross_site()),
        _ => Ok(()),
    }
}

/// Every check that does not need the body or the database, in order.
pub fn check_request(
    method: &Method,
    path: &str,
    headers: &HeaderMap,
    port: u16,
) -> Result<(), ApiError> {
    if !host_allowed(header_str(headers, header::HOST), port) {
        return Err(ApiError::bad_host());
    }
    if method == Method::OPTIONS {
        return Err(ApiError::method_not_allowed());
    }
    if is_api_path(path) && !is_safe_method(method) {
        check_origin(headers, port)?;
        if !is_json_content_type(header_str(headers, header::CONTENT_TYPE)) {
            return Err(ApiError::unsupported_media_type());
        }
    } else if is_api_path(path) && headers.contains_key(header::UPGRADE) {
        // A WebSocket upgrade is a GET, but a page on another site may open one and read what
        // it sends: browsers always send `Origin` with it.
        check_origin(headers, port)?;
    }
    Ok(())
}

pub(crate) async fn middleware(
    State(state): State<Arc<AppState>>,
    req: Request,
    next: Next,
) -> Response {
    match check_request(req.method(), req.uri().path(), req.headers(), state.port) {
        Ok(()) => next.run(req).await,
        Err(e) => e.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    const PORT: u16 = 7801;

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.append(*k, HeaderValue::from_str(v).unwrap());
        }
        h
    }

    #[test]
    fn hosts() {
        for (host, ok) in [
            (Some("127.0.0.1:7801"), true),
            (Some("localhost:7801"), true),
            (Some("LOCALHOST:7801"), true),
            (Some("127.0.0.1"), false),
            (Some("localhost"), false),
            (Some("127.0.0.1:7802"), false),
            (Some("evil.example:7801"), false),
            (Some("[::1]:7801"), false),
            (Some("127.0.0.1:7801.evil.example"), false),
            (None, false),
        ] {
            assert_eq!(host_allowed(host, PORT), ok, "{host:?}");
        }
    }

    #[test]
    fn origins() {
        for (origin, ok) in [
            ("http://127.0.0.1:7801", true),
            ("http://localhost:7801", true),
            ("HTTP://LocalHost:7801", true),
            ("https://127.0.0.1:7801", false),
            ("http://127.0.0.1:7802", false),
            ("http://evil.example", false),
            ("null", false),
            ("", false),
        ] {
            assert_eq!(origin_allowed(origin, PORT), ok, "{origin}");
        }
    }

    #[test]
    fn content_types() {
        for (ct, ok) in [
            (Some("application/json"), true),
            (Some("application/json; charset=utf-8"), true),
            (Some("Application/JSON ;charset=UTF-8"), true),
            (Some("text/plain"), false),
            (Some("application/json-patch+json"), false),
            (Some("application/x-www-form-urlencoded"), false),
            (None, false),
        ] {
            assert_eq!(is_json_content_type(ct), ok, "{ct:?}");
        }
    }

    #[test]
    fn api_paths() {
        assert!(is_api_path("/api"));
        assert!(is_api_path("/api/auth/state"));
        assert!(!is_api_path("/apix"));
        assert!(!is_api_path("/agents"));
    }

    fn code(r: Result<(), ApiError>) -> Option<&'static str> {
        r.err().map(|e| e.code)
    }

    #[test]
    fn order_host_first() {
        let h = headers(&[
            ("host", "evil.example:7801"),
            ("origin", "http://evil.example"),
        ]);
        assert_eq!(
            code(check_request(&Method::OPTIONS, "/api/x", &h, PORT)),
            Some("BAD_HOST")
        );
    }

    #[test]
    fn order_method_before_origin() {
        let h = headers(&[
            ("host", "127.0.0.1:7801"),
            ("origin", "http://evil.example"),
        ]);
        assert_eq!(
            code(check_request(&Method::OPTIONS, "/api/x", &h, PORT)),
            Some("METHOD_NOT_ALLOWED")
        );
    }

    #[test]
    fn order_origin_before_content_type() {
        let h = headers(&[
            ("host", "127.0.0.1:7801"),
            ("origin", "http://evil.example"),
            ("content-type", "text/plain"),
        ]);
        assert_eq!(
            code(check_request(&Method::POST, "/api/x", &h, PORT)),
            Some("CROSS_SITE")
        );
    }

    #[test]
    fn non_get_needs_json_even_without_body() {
        for method in [Method::POST, Method::DELETE, Method::PUT, Method::PATCH] {
            let h = headers(&[("host", "127.0.0.1:7801")]);
            assert_eq!(
                code(check_request(&method, "/api/x", &h, PORT)),
                Some("UNSUPPORTED_MEDIA_TYPE"),
                "{method}"
            );
            let h = headers(&[
                ("host", "127.0.0.1:7801"),
                ("origin", "http://localhost:7801"),
                ("content-type", "application/json"),
            ]);
            assert_eq!(code(check_request(&method, "/api/x", &h, PORT)), None);
        }
    }

    #[test]
    fn get_and_head_skip_origin_and_content_type() {
        for method in [Method::GET, Method::HEAD] {
            let h = headers(&[
                ("host", "127.0.0.1:7801"),
                ("origin", "http://evil.example"),
            ]);
            assert_eq!(code(check_request(&method, "/api/x", &h, PORT)), None);
        }
    }

    #[test]
    fn web_paths_skip_origin_and_content_type() {
        let h = headers(&[
            ("host", "127.0.0.1:7801"),
            ("origin", "http://evil.example"),
        ]);
        assert_eq!(
            code(check_request(&Method::POST, "/agents", &h, PORT)),
            None
        );
    }

    #[test]
    fn upgrades_check_origin() {
        let h = headers(&[
            ("host", "127.0.0.1:7801"),
            ("upgrade", "websocket"),
            ("origin", "http://evil.example"),
        ]);
        assert_eq!(
            code(check_request(&Method::GET, "/api/events", &h, PORT)),
            Some("CROSS_SITE")
        );
        let h = headers(&[
            ("host", "127.0.0.1:7801"),
            ("upgrade", "websocket"),
            ("origin", "http://127.0.0.1:7801"),
        ]);
        assert_eq!(
            code(check_request(&Method::GET, "/api/events", &h, PORT)),
            None
        );
        // Without `Upgrade`, a cross-site GET passes here (`SameSite=Strict` keeps the cookie
        // off it).
        let h = headers(&[
            ("host", "127.0.0.1:7801"),
            ("origin", "http://evil.example"),
        ]);
        assert_eq!(
            code(check_request(&Method::GET, "/api/events", &h, PORT)),
            None
        );
        // Not the API: the web files are not upgraded.
        let h = headers(&[
            ("host", "127.0.0.1:7801"),
            ("upgrade", "websocket"),
            ("origin", "http://evil.example"),
        ]);
        assert_eq!(code(check_request(&Method::GET, "/agents", &h, PORT)), None);
    }

    #[test]
    fn websocket_origin_rule() {
        let ok = headers(&[("origin", "http://127.0.0.1:7801")]);
        assert!(check_origin(&ok, PORT).is_ok());
        assert!(check_origin(&HeaderMap::new(), PORT).is_ok());
        let bad = headers(&[("origin", "http://evil.example")]);
        assert_eq!(code(check_origin(&bad, PORT)), Some("CROSS_SITE"));
    }
}
