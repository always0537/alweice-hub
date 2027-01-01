use axum::http::{HeaderMap, Method};

pub use hub_base::guard::{
    UPLOAD_HEADER, check_origin, host_allowed, is_api_path, is_json_content_type, is_safe_method,
    origin_allowed,
};

use crate::config::ProxyOrigin;
use crate::error::ApiError;
use crate::rules::path_rules;

pub fn is_upload_request(method: &Method, path: &str, headers: &HeaderMap) -> bool {
    hub_base::guard::is_upload_request(path_rules(), method, path, headers)
}

pub fn check_request(
    method: &Method,
    path: &str,
    headers: &HeaderMap,
    port: u16,
    proxies: &[ProxyOrigin],
) -> Result<(), ApiError> {
    hub_base::guard::check_request(path_rules(), method, path, headers, port, proxies)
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

    #[test]
    fn an_opaque_origin_is_refused() {
        let post = [("content-type", "application/json")];
        let socket = [("upgrade", "websocket")];
        for (method, path, more) in [
            (Method::POST, "/api/x", post),
            (Method::GET, "/api/events", socket),
        ] {
            let mut h = headers(&[("host", "127.0.0.1:7801"), ("origin", "null")]);
            h.extend(headers(&more));
            let refused = check_request(&method, path, &h, PORT, &[]).unwrap_err();
            assert_eq!(
                (refused.status.as_u16(), refused.code),
                (403, "CROSS_SITE"),
                "{method} {path}"
            );
        }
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
