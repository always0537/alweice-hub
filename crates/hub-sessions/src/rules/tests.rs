use axum::http::{HeaderMap, HeaderValue, Method, header};
use hub_base::guard::{UPLOAD_HEADER, check_request, is_api_path};
use hub_base::lock::allowed_while_locked;
use hub_base::paths::PathRules;

use super::*;

const PORT: u16 = 7801;

const ID: &str = "01JF9Q0000000000000000000";

fn path_rules() -> PathRules {
    PathRules::new([rules(), hub_agents::rules()].concat())
}

fn refusal(
    method: &Method,
    path: &str,
    more: &[(&'static str, &'static str)],
) -> Option<&'static str> {
    let mut headers = HeaderMap::new();
    headers.insert(header::HOST, HeaderValue::from_static("127.0.0.1:7801"));
    for (name, value) in more {
        headers.insert(*name, HeaderValue::from_static(value));
    }
    let checked = check_request(&path_rules(), method, path, &headers, PORT, &[]);
    checked.err().map(|e| e.code)
}

fn assert_needs_an_unlocked_sign_in(method: &Method, path: &str) {
    assert!(is_api_path(path), "{path}");
    assert!(!allowed_while_locked(method, path), "{method} {path}");
    let evil = [("host", "evil.example")];
    assert_eq!(refusal(method, path, &evil), Some("BAD_HOST"), "{path}");
}

#[test]
fn reads_need_sign_in() {
    for path in [
        "/api/quotas".to_string(),
        "/api/agents/prompts".to_string(),
        format!("/api/agents/{ID}/recent-folders"),
        format!("/api/pictures/{ID}"),
        format!("/api/pictures/{ID}/view"),
    ] {
        assert_needs_an_unlocked_sign_in(&Method::GET, &path);
        assert_eq!(refusal(&Method::GET, &path, &[]), None, "{path}");
    }
}

#[test]
fn writes_need_sign_in_and_same_origin() {
    for (method, path) in [
        (Method::PUT, format!("/api/sessions/{ID}/pin")),
        (Method::POST, format!("/api/sessions/{ID}/seen")),
        (Method::POST, "/api/sessions/import".to_string()),
        (Method::DELETE, format!("/api/sessions/{ID}")),
        (Method::DELETE, format!("/api/agents/{ID}")),
    ] {
        assert_needs_an_unlocked_sign_in(&method, &path);
        let json = ("content-type", "application/json");
        let elsewhere = ("origin", "http://evil.example");
        for (headers, refused) in [
            (vec![json], None),
            (vec![json, elsewhere], Some("CROSS_SITE")),
            (vec![], Some("UNSUPPORTED_MEDIA_TYPE")),
            (vec![(UPLOAD_HEADER, "1")], Some("UNSUPPORTED_MEDIA_TYPE")),
        ] {
            let got = refusal(&method, &path, &headers);
            assert_eq!(got, refused, "{method} {path} {headers:?}");
        }
    }
}

#[test]
fn prompts_go_to_a_browser_only() {
    let rules = path_rules();
    for path in ["/api/agents/prompts", "/api/agents/a1/prompt"] {
        assert_eq!(rules.forward_of(path), Forward::BrowserOnly, "{path}");
    }
}

#[test]
fn how_much_a_prompt_may_hold() {
    let rules = path_rules();
    for forwarded in [false, true] {
        let limit = rules.limit_of("/api/agents/a1/prompt", forwarded);
        assert_eq!(limit, 1024 * 1024);
    }
}

#[test]
fn an_uploaded_picture_needs_the_mark_or_a_json_type() {
    let upload = "/api/attachments";
    assert_needs_an_unlocked_sign_in(&Method::PUT, upload);
    for (headers, refused) in [
        (vec![(UPLOAD_HEADER, "1")], None),
        (vec![("content-type", "application/json")], None),
        (
            vec![("content-type", "image/png")],
            Some("UNSUPPORTED_MEDIA_TYPE"),
        ),
    ] {
        let got = refusal(&Method::PUT, upload, &headers);
        assert_eq!(got, refused, "{headers:?}");
    }
}

#[test]
fn an_agent_needs_neither_an_origin_nor_a_json_type() {
    for (method, headers, refused) in [
        (Method::POST, vec![], None),
        (Method::POST, vec![("origin", "https://evil.example")], None),
        (
            Method::POST,
            vec![("host", "evil.example")],
            Some("BAD_HOST"),
        ),
        (Method::OPTIONS, vec![], Some("METHOD_NOT_ALLOWED")),
    ] {
        let got = refusal(&method, MCP_PATH, &headers);
        assert_eq!(got, refused, "{method} {headers:?}");
    }
}
