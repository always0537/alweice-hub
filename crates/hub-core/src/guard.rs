//! The checks every request passes before routing, in this order: Host, method, Origin,
//! Content-Type (then the body limit and sign-in, see `server`).
//!
//! Listening on 127.0.0.1 is not enough. A site that points its own name at 127.0.0.1 (DNS
//! rebinding) is same-origin with the core, so only `127.0.0.1:<port>`, `localhost:<port>` and
//! the origins listed in `proxy-origins` (the user's own reverse proxies on this machine, set
//! only from the terminal) are accepted as Host. Pages on other sites can send requests without
//! reading the answers; browsers always send `Origin` on such non-GET requests, and requiring
//! `application/json` forces a CORS preflight, which `OPTIONS` → 405 refuses. A streamed upload
//! or a save has another type ([`is_upload_request`]): its `X-Alweice-Upload` header forces the
//! same preflight (ADR-38-3).

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::{HeaderMap, Method, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::attachments::api::UPLOAD_PATH as PICTURE_UPLOAD_PATH;
use crate::config::ProxyOrigin;
use crate::error::ApiError;
use crate::files::edit::EDIT_PATH;
use crate::files::transfer::{FILE_PATH as TRANSFER_FILE_PATH, PART_PATH as TRANSFER_PART_PATH};
use crate::files::upload::UPLOAD_PATH;
use crate::files::view::TEXT_PATH as VIEW_TEXT_PATH;
use crate::server::AppState;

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

/// A streamed upload (ADR-38-3): a `PUT` to `/api/files/upload`, `/api/files/edit` (a save, which
/// may hold a whole file) or `/api/attachments` (a picture for an agent), or to any of them on
/// another machine (`/api/machines/<id>/api/files/upload`),
/// or a transfer's `PUT` of file data (`/api/files/transfer/part`, `/api/files/transfer/file`;
/// PRD-39 sends those straight to the machine over its data link, never forwarded), or the text of
/// an html preview (`/api/files/view-text`, this core's only: so is the token it is for), with
/// exactly one `X-Alweice-Upload: 1`. It needs no JSON `Content-Type` and is not held to the body
/// limit; a route that needs one limits what it reads itself.
pub fn is_upload_request(method: &Method, path: &str, headers: &HeaderMap) -> bool {
    let mut marks = headers.get_all(UPLOAD_HEADER).iter();
    let marked = matches!((marks.next(), marks.next()), (Some(v), None) if v.as_bytes() == b"1");
    let forwarded = || {
        path.strip_prefix("/api/machines/")
            .and_then(|after| after.split_once('/'))
            .is_some_and(|(id, rest)| {
                let paths = [UPLOAD_PATH, EDIT_PATH, PICTURE_UPLOAD_PATH];
                !id.is_empty() && paths.iter().any(|p| p.strip_prefix('/') == Some(rest))
            })
    };
    let transfer = path == TRANSFER_PART_PATH || path == TRANSFER_FILE_PATH;
    let paths = [UPLOAD_PATH, EDIT_PATH, PICTURE_UPLOAD_PATH, VIEW_TEXT_PATH];
    let own = paths.contains(&path) || transfer;
    method == Method::PUT && marked && (own || forwarded())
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
        if !is_upload_request(method, path, headers)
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
    State(state): State<Arc<AppState>>,
    req: Request,
    next: Next,
) -> Response {
    match check_request(
        req.method(),
        req.uri().path(),
        req.headers(),
        state.port,
        &state.config.proxy_origins,
    ) {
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
            assert_eq!(host_allowed(host, PORT, &[]), ok, "{host:?}");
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
            assert_eq!(origin_allowed(origin, PORT, &[]), ok, "{origin}");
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
            code(check_request(&Method::OPTIONS, "/api/x", &h, PORT, &[])),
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
            code(check_request(&Method::OPTIONS, "/api/x", &h, PORT, &[])),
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
            code(check_request(&Method::POST, "/api/x", &h, PORT, &[])),
            Some("CROSS_SITE")
        );
    }

    #[test]
    fn non_get_needs_json_even_without_body() {
        for method in [Method::POST, Method::DELETE, Method::PUT, Method::PATCH] {
            let h = headers(&[("host", "127.0.0.1:7801")]);
            assert_eq!(
                code(check_request(&method, "/api/x", &h, PORT, &[])),
                Some("UNSUPPORTED_MEDIA_TYPE"),
                "{method}"
            );
            let h = headers(&[
                ("host", "127.0.0.1:7801"),
                ("origin", "http://localhost:7801"),
                ("content-type", "application/json"),
            ]);
            assert_eq!(code(check_request(&method, "/api/x", &h, PORT, &[])), None);
        }
    }

    #[test]
    fn get_and_head_skip_origin_and_content_type() {
        for method in [Method::GET, Method::HEAD] {
            let h = headers(&[
                ("host", "127.0.0.1:7801"),
                ("origin", "http://evil.example"),
            ]);
            assert_eq!(code(check_request(&method, "/api/x", &h, PORT, &[])), None);
        }
    }

    #[test]
    fn web_paths_skip_origin_and_content_type() {
        let h = headers(&[
            ("host", "127.0.0.1:7801"),
            ("origin", "http://evil.example"),
        ]);
        assert_eq!(
            code(check_request(&Method::POST, "/agents", &h, PORT, &[])),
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
            code(check_request(&Method::GET, "/api/events", &h, PORT, &[])),
            Some("CROSS_SITE")
        );
        let h = headers(&[
            ("host", "127.0.0.1:7801"),
            ("upgrade", "websocket"),
            ("origin", "http://127.0.0.1:7801"),
        ]);
        assert_eq!(
            code(check_request(&Method::GET, "/api/events", &h, PORT, &[])),
            None
        );
        // Without `Upgrade`, a cross-site GET passes here (`SameSite=Strict` keeps the cookie
        // off it).
        let h = headers(&[
            ("host", "127.0.0.1:7801"),
            ("origin", "http://evil.example"),
        ]);
        assert_eq!(
            code(check_request(&Method::GET, "/api/events", &h, PORT, &[])),
            None
        );
        // Not the API: the web files are not upgraded.
        let h = headers(&[
            ("host", "127.0.0.1:7801"),
            ("upgrade", "websocket"),
            ("origin", "http://evil.example"),
        ]);
        assert_eq!(
            code(check_request(&Method::GET, "/agents", &h, PORT, &[])),
            None
        );
    }

    fn upload_headers(mark: Option<&str>, origin: &str) -> HeaderMap {
        let mut pairs = vec![
            ("host", "127.0.0.1:7801"),
            ("origin", origin),
            ("content-type", "application/octet-stream"),
        ];
        if let Some(mark) = mark {
            pairs.push(("x-alweice-upload", mark));
        }
        headers(&pairs)
    }

    #[test]
    fn a_streamed_upload_needs_no_json() {
        const OWN: &str = "http://127.0.0.1:7801";
        for (method, path, mark, want) in [
            (Method::PUT, "/api/files/upload", Some("1"), None),
            (
                Method::PUT,
                "/api/machines/m1/api/files/upload",
                Some("1"),
                None,
            ),
            (Method::PUT, "/api/files/edit", Some("1"), None),
            (
                Method::PUT,
                "/api/machines/m1/api/files/edit",
                Some("1"),
                None,
            ),
            (
                Method::PUT,
                "/api/files/edit",
                None,
                Some("UNSUPPORTED_MEDIA_TYPE"),
            ),
            (
                Method::PUT,
                "/api/files/edit",
                Some("0"),
                Some("UNSUPPORTED_MEDIA_TYPE"),
            ),
            (
                Method::POST,
                "/api/files/edit",
                Some("1"),
                Some("UNSUPPORTED_MEDIA_TYPE"),
            ),
            (
                Method::PUT,
                "/api/files/edit/x",
                Some("1"),
                Some("UNSUPPORTED_MEDIA_TYPE"),
            ),
            (
                Method::PUT,
                "/api/machines/m1/api/files/edit",
                None,
                Some("UNSUPPORTED_MEDIA_TYPE"),
            ),
            (
                Method::POST,
                "/api/machines/m1/api/files/edit",
                Some("1"),
                Some("UNSUPPORTED_MEDIA_TYPE"),
            ),
            (
                Method::PUT,
                "/api/machines/m1/api/files/edit/x",
                Some("1"),
                Some("UNSUPPORTED_MEDIA_TYPE"),
            ),
            (Method::PUT, "/api/attachments", Some("1"), None),
            (
                Method::PUT,
                "/api/machines/m1/api/attachments",
                Some("1"),
                None,
            ),
            (
                Method::PUT,
                "/api/attachments",
                None,
                Some("UNSUPPORTED_MEDIA_TYPE"),
            ),
            (
                Method::PUT,
                "/api/attachments/x",
                Some("1"),
                Some("UNSUPPORTED_MEDIA_TYPE"),
            ),
            (Method::PUT, "/api/files/view-text", Some("1"), None),
            (
                Method::PUT,
                "/api/files/view-text",
                None,
                Some("UNSUPPORTED_MEDIA_TYPE"),
            ),
            (
                Method::PUT,
                "/api/files/view-text",
                Some("0"),
                Some("UNSUPPORTED_MEDIA_TYPE"),
            ),
            (
                Method::POST,
                "/api/files/view-text",
                Some("1"),
                Some("UNSUPPORTED_MEDIA_TYPE"),
            ),
            (
                Method::PUT,
                "/api/machines/m1/api/files/view-text",
                Some("1"),
                Some("UNSUPPORTED_MEDIA_TYPE"),
            ),
            (
                Method::PUT,
                "/api/files/upload",
                None,
                Some("UNSUPPORTED_MEDIA_TYPE"),
            ),
            (
                Method::PUT,
                "/api/files/upload",
                Some("0"),
                Some("UNSUPPORTED_MEDIA_TYPE"),
            ),
            (
                Method::PUT,
                "/api/files/upload",
                Some("1 "),
                Some("UNSUPPORTED_MEDIA_TYPE"),
            ),
            (
                Method::POST,
                "/api/files/upload",
                Some("1"),
                Some("UNSUPPORTED_MEDIA_TYPE"),
            ),
            (
                Method::PUT,
                "/api/files/upload/plan",
                Some("1"),
                Some("UNSUPPORTED_MEDIA_TYPE"),
            ),
            (
                Method::PUT,
                "/api/machines/m1/api/files/uploadx",
                Some("1"),
                Some("UNSUPPORTED_MEDIA_TYPE"),
            ),
            (
                Method::PUT,
                "/api/machines//api/files/upload",
                Some("1"),
                Some("UNSUPPORTED_MEDIA_TYPE"),
            ),
            (
                Method::PUT,
                "/api/machines/m1/x/api/files/upload",
                Some("1"),
                Some("UNSUPPORTED_MEDIA_TYPE"),
            ),
            (
                Method::PUT,
                "/api/files/upload/",
                Some("1"),
                Some("UNSUPPORTED_MEDIA_TYPE"),
            ),
        ] {
            let h = upload_headers(mark, OWN);
            assert_eq!(
                code(check_request(&method, path, &h, PORT, &[])),
                want,
                "{method} {path} {mark:?}"
            );
        }
        let mut twice = upload_headers(Some("1"), OWN);
        twice.append(UPLOAD_HEADER, HeaderValue::from_static("1"));
        let evil = upload_headers(Some("1"), "http://evil.example");
        for path in [
            "/api/files/upload",
            "/api/files/edit",
            "/api/machines/m1/api/files/edit",
        ] {
            let put = |h: &HeaderMap| code(check_request(&Method::PUT, path, h, PORT, &[]));
            assert_eq!(put(&twice), Some("UNSUPPORTED_MEDIA_TYPE"), "{path}");
            assert_eq!(put(&evil), Some("CROSS_SITE"), "{path}");
        }
        let h = upload_headers(Some("1"), OWN);
        assert_eq!(
            code(check_request(
                &Method::OPTIONS,
                "/api/files/upload",
                &h,
                PORT,
                &[]
            )),
            Some("METHOD_NOT_ALLOWED")
        );
    }

    #[test]
    fn a_transfer_put_of_file_data_needs_no_json() {
        const OWN: &str = "http://127.0.0.1:7801";
        for (method, path, want) in [
            (Method::PUT, "/api/files/transfer/part", None),
            (Method::PUT, "/api/files/transfer/file", None),
            (
                Method::POST,
                "/api/files/transfer/part",
                Some("UNSUPPORTED_MEDIA_TYPE"),
            ),
            (
                Method::POST,
                "/api/files/transfer/file",
                Some("UNSUPPORTED_MEDIA_TYPE"),
            ),
            (
                Method::PUT,
                "/api/files/transfer/partx",
                Some("UNSUPPORTED_MEDIA_TYPE"),
            ),
            (
                Method::PUT,
                "/api/files/transfer/part/",
                Some("UNSUPPORTED_MEDIA_TYPE"),
            ),
            (
                Method::PUT,
                "/api/machines/m1/api/files/transfer/part",
                Some("UNSUPPORTED_MEDIA_TYPE"),
            ),
            (
                Method::PUT,
                "/api/machines/m1/api/files/transfer/file",
                Some("UNSUPPORTED_MEDIA_TYPE"),
            ),
        ] {
            let h = upload_headers(Some("1"), OWN);
            assert_eq!(
                code(check_request(&method, path, &h, PORT, &[])),
                want,
                "{method} {path}"
            );
        }
        let h = upload_headers(None, OWN);
        assert_eq!(
            code(check_request(
                &Method::PUT,
                "/api/files/transfer/part",
                &h,
                PORT,
                &[]
            )),
            Some("UNSUPPORTED_MEDIA_TYPE")
        );
    }

    #[test]
    fn an_upload_is_marked_once() {
        let mut h = upload_headers(Some("1"), "http://127.0.0.1:7801");
        h.append("x-alweice-upload", HeaderValue::from_static("1"));
        assert!(!is_upload_request(&Method::PUT, "/api/files/upload", &h));
        let h = upload_headers(Some("1"), "http://127.0.0.1:7801");
        assert!(is_upload_request(&Method::PUT, "/api/files/upload", &h));
    }

    #[test]
    fn websocket_origin_rule() {
        let ok = headers(&[("origin", "http://127.0.0.1:7801")]);
        assert!(check_origin(&ok, PORT, &[]).is_ok());
        assert!(check_origin(&HeaderMap::new(), PORT, &[]).is_ok());
        let bad = headers(&[("origin", "http://evil.example")]);
        assert_eq!(code(check_origin(&bad, PORT, &[])), Some("CROSS_SITE"));
    }

    fn proxies(raws: &[&str]) -> Vec<ProxyOrigin> {
        raws.iter()
            .map(|r| ProxyOrigin::parse(r).unwrap())
            .collect()
    }

    #[test]
    fn hosts_with_proxies() {
        let p = proxies(&["https://mypc.example.ts.net", "http://b.lan:8080"]);
        for (host, ok) in [
            (Some("mypc.example.ts.net"), true),
            (Some("MYPC.Example.ts.net"), true),
            (Some("mypc.example.ts.net:443"), true),
            (Some("b.lan:8080"), true),
            (Some("127.0.0.1:7801"), true),
            (Some("localhost:7801"), true),
            (Some("mypc.example.ts.net:8443"), false),
            (Some("mypc.example.ts.net:80"), false),
            (Some("mypc.example.ts.net.evil.example"), false),
            (Some("x.mypc.example.ts.net"), false),
            (Some("evilmypc.example.ts.net"), false),
            (Some("b.lan"), false),
            (Some("b.lan:80"), false),
            (Some("evil.example"), false),
            (None, false),
        ] {
            assert_eq!(host_allowed(host, PORT, &p), ok, "{host:?}");
        }
    }

    #[test]
    fn origins_with_proxies() {
        let p = proxies(&["https://mypc.example.ts.net", "http://b.lan:8080"]);
        for (origin, ok) in [
            ("https://mypc.example.ts.net", true),
            ("HTTPS://MyPC.example.ts.net", true),
            ("https://mypc.example.ts.net:443", true),
            ("http://b.lan:8080", true),
            ("http://127.0.0.1:7801", true),
            ("http://mypc.example.ts.net", false),
            ("https://mypc.example.ts.net:8443", false),
            ("https://mypc.example.ts.net.evil.example", false),
            ("https://x.mypc.example.ts.net", false),
            ("https://evil.example", false),
            ("http://b.lan", false),
            ("https://b.lan:8080", false),
            ("null", false),
            ("", false),
        ] {
            assert_eq!(origin_allowed(origin, PORT, &p), ok, "{origin}");
        }
    }

    #[test]
    fn upgrades_with_proxies() {
        let p = proxies(&["https://mypc.example.ts.net"]);
        let h = headers(&[
            ("host", "mypc.example.ts.net"),
            ("upgrade", "websocket"),
            ("origin", "https://mypc.example.ts.net"),
        ]);
        assert_eq!(
            code(check_request(&Method::GET, "/api/events", &h, PORT, &p)),
            None
        );
        let h = headers(&[
            ("host", "mypc.example.ts.net"),
            ("upgrade", "websocket"),
            ("origin", "https://evil.example"),
        ]);
        assert_eq!(
            code(check_request(&Method::GET, "/api/events", &h, PORT, &p)),
            Some("CROSS_SITE")
        );
        let h = headers(&[
            ("host", "evil.example"),
            ("upgrade", "websocket"),
            ("origin", "https://mypc.example.ts.net"),
        ]);
        assert_eq!(
            code(check_request(&Method::GET, "/api/events", &h, PORT, &p)),
            Some("BAD_HOST")
        );
        // A non-GET through the proxy passes Origin, then still needs JSON.
        let h = headers(&[
            ("host", "mypc.example.ts.net"),
            ("origin", "https://mypc.example.ts.net"),
        ]);
        assert_eq!(
            code(check_request(&Method::POST, "/api/x", &h, PORT, &p)),
            Some("UNSUPPORTED_MEDIA_TYPE")
        );
    }
}
