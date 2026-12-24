use axum::http::header::{self, HeaderMap, HeaderValue};

use super::*;

#[test]
fn this_cores_own_routes_are_not_forwarded() {
    for rest in [
        "events",
        "hub/stop",
        "hub/update",
        "hub/update/x",
        "auth/state",
        "auth/login",
        "auth/logout",
        "auth",
        "activity",
        "lock",
        "unlock",
        "unlock/passkey",
        "devices",
        "devices/x",
        "passkey/x",
        "passkey",
        "push/x",
        "push",
        "x/../events",
        "./hub/stop",
        "files/link",
        "files/link/resolve",
        "files/view-token",
        "files/view-token/renew",
        "files/view-text",
        "transfers",
        "transfers/plan",
        "transfers/01JF/cancel",
    ] {
        assert!(!is_forwarded(rest), "{rest}");
    }
    for rest in [
        "hub",
        "sessions",
        "sessions/01J/messages",
        "agents/A1/recent-folders",
        "agents",
        "dirs",
        "pictures/abc/view",
        "attachments",
        "attachments/abc.png",
        "machines",
        "eventsx",
        "lockers",
        "pushed",
        "hub/stopped",
        "hub/updates",
        "authors",
        "files/list",
        "files/raw",
        "files/stat",
        "files/links",
        "files/view-tokens",
        "files/view-texts",
    ] {
        assert!(is_forwarded(rest), "{rest}");
    }
}

#[test]
fn sign_in_paths() {
    // Decoded, as sent: either being one is enough.
    for (rest, raw) in [
        ("agents/sign-ins", "agents/sign-ins"),
        ("agents/x/sign-in", "agents/x/sign-in"),
        ("agents/x/sign-in/code", "agents/x/sign-in/code"),
        ("agents/x/sign-in", "agents/x/sign%2Din"),
        ("agents/sign-ins", "%61gents/sign-ins"),
        // One segment as sent, two once decoded.
        ("agents/x/y/sign-in", "agents/x%2Fy/sign-in"),
        ("files/list", "f%69les/list"),
    ] {
        assert!(is_browser_only(rest) || is_browser_only(raw), "{raw}");
        assert!(is_forwarded(rest) && is_forwarded(raw), "{raw}");
    }
    for rest in [
        "agents",
        "agents/x",
        "agents/x/account",
        "agents/x/sign-in-other",
        "agents/sign-ins-other",
        "sessions/x/sign-in",
        "filesystem",
    ] {
        assert!(!is_browser_only(rest), "{rest}");
    }
}

#[test]
fn plugin_paths() {
    // Decoded, as sent: either being one is enough.
    for (rest, raw) in [
        ("plugins", "plugins"),
        ("plugins/jobs", "plugins/jobs"),
        ("plugins/marketplaces", "plugins/marketplaces"),
        (
            "plugins/marketplaces/x/refresh",
            "plugins/marketplaces/x/refresh",
        ),
        (
            "plugins/installed/jira/agents/x",
            "plugins/installed/jira/agents/x",
        ),
        ("plugins", "%70lugins"),
        ("plugins/jobs", "plugins%2Fjobs"),
        // Something else once decoded.
        ("plugins\u{0}/jobs", "plugins/jobs"),
    ] {
        assert!(is_browser_only(rest) || is_browser_only(raw), "{raw}");
        assert!(is_forwarded(rest) && is_forwarded(raw), "{raw}");
    }
    for rest in ["pluginsx", "plugin", "agents/plugins", "sessions/plugins"] {
        assert!(!is_browser_only(rest), "{rest}");
    }
}

fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
    let mut h = HeaderMap::new();
    for (k, v) in pairs {
        h.append(
            HeaderName::from_bytes(k.as_bytes()).unwrap(),
            HeaderValue::from_str(v).unwrap(),
        );
    }
    h
}

#[test]
fn what_goes_out_has_the_remote_token_and_host_only() {
    let incoming = headers(&[
        ("Host", "127.0.0.1:7801"),
        ("Cookie", "hub_session_7801=abc"),
        ("Authorization", "Bearer local-token"),
        ("Origin", "http://127.0.0.1:7801"),
        ("Referer", "http://127.0.0.1:7801/"),
        ("Connection", "keep-alive, x-foo"),
        ("Keep-Alive", "timeout=5"),
        ("X-Foo", "1"),
        ("TE", "trailers"),
        ("Transfer-Encoding", "chunked"),
        ("Upgrade", "websocket"),
        ("Proxy-Authorization", "Basic x"),
        ("Content-Length", "12"),
        ("Content-Type", "application/json"),
        ("Accept", "application/json"),
        ("X-Bar", "2"),
        ("X-Alweice-Via", "browser"),
    ]);
    let out = request_headers(&incoming, "127.0.0.1:9000", "remote-token");
    assert_eq!(out[header::HOST], "127.0.0.1:9000");
    assert_eq!(out[header::AUTHORIZATION], "Bearer remote-token");
    assert_eq!(out.get_all(header::AUTHORIZATION).iter().count(), 1);
    assert_eq!(out.get_all(header::HOST).iter().count(), 1);
    assert_eq!(out[header::CONTENT_TYPE], "application/json");
    assert_eq!(out[header::ACCEPT], "application/json");
    assert_eq!(out["x-bar"], "2");
    for gone in [
        "cookie",
        "origin",
        "referer",
        "connection",
        "keep-alive",
        "x-foo",
        "te",
        "transfer-encoding",
        "upgrade",
        "proxy-authorization",
        "content-length",
        "x-alweice-via",
    ] {
        assert!(!out.contains_key(gone), "{gone}: {out:?}");
    }
}

#[test]
fn what_comes_back_has_no_cookie_and_no_hop_by_hop() {
    let incoming = headers(&[
        ("Set-Cookie", "a=b"),
        ("Set-Cookie", "c=d"),
        ("Connection", "close, x-hop"),
        ("X-Hop", "1"),
        ("Keep-Alive", "timeout=5"),
        ("Proxy-Authenticate", "Basic"),
        ("Trailer", "x"),
        ("Transfer-Encoding", "chunked"),
        ("Content-Security-Policy", "default-src 'none'"),
        ("Cache-Control", "no-store"),
        ("Content-Type", "text/html; charset=utf-8"),
        ("Content-Length", "5"),
        ("X-Content-Type-Options", "nosniff"),
    ]);
    let out = response_headers(&incoming);
    for gone in [
        "set-cookie",
        "connection",
        "x-hop",
        "keep-alive",
        "proxy-authenticate",
        "trailer",
        "transfer-encoding",
    ] {
        assert!(!out.contains_key(gone), "{gone}: {out:?}");
    }
    assert_eq!(out[header::CONTENT_SECURITY_POLICY], "default-src 'none'");
    assert_eq!(out[header::CACHE_CONTROL], "no-store");
    assert_eq!(out[header::CONTENT_TYPE], "text/html; charset=utf-8");
    assert_eq!(out[header::CONTENT_LENGTH], "5");
    assert_eq!(out["x-content-type-options"], "nosniff");
}

#[test]
fn the_rest_is_taken_as_sent() {
    assert_eq!(raw_rest("/api/machines/m1/api/hub"), Some("hub"));
    assert_eq!(
        raw_rest("/api/machines/m1/api/sessions/a%2Fb/x"),
        Some("sessions/a%2Fb/x")
    );
    assert_eq!(raw_rest("/api/machines/m1/apix/hub"), None);
}

#[test]
fn only_the_remotes_sign_in_answers_are_auth_errors() {
    let code = |c: &str| format!(r#"{{"error":{{"code":"{c}","message":"x"}}}}"#);
    assert!(is_auth_error(StatusCode::UNAUTHORIZED, b""));
    assert!(is_auth_error(StatusCode::LOCKED, code("LOCKED").as_bytes()));
    assert!(is_auth_error(
        StatusCode::FORBIDDEN,
        code("NO_PASSWORD").as_bytes()
    ));
    assert!(!is_auth_error(
        StatusCode::FORBIDDEN,
        code("BROWSER_ONLY").as_bytes()
    ));
    assert!(!is_auth_error(StatusCode::FORBIDDEN, b"not json"));
    assert!(!is_auth_error(
        StatusCode::OK,
        code("NO_PASSWORD").as_bytes()
    ));
    assert!(!is_auth_error(StatusCode::NOT_FOUND, b""));
}

#[test]
fn a_picture_pages_policy_names_this_core() {
    let remote = "127.0.0.1:9000";
    let policy = "sandbox allow-scripts; default-src 'none'; script-src 'unsafe-inline' \
                  http://127.0.0.1:9000/picture-lib/ https://127.0.0.1:9000/picture-lib/; \
                  img-src data: blob:; frame-ancestors http://127.0.0.1:9000 https://127.0.0.1:9000";
    assert_eq!(
        point_csp_here(policy, remote, "127.0.0.1:7801"),
        "sandbox allow-scripts; default-src 'none'; script-src 'unsafe-inline' \
         http://127.0.0.1:7801/picture-lib/ https://127.0.0.1:7801/picture-lib/; \
         img-src data: blob:; frame-ancestors http://127.0.0.1:7801 https://127.0.0.1:7801"
    );
    // Through a proxy name.
    assert_eq!(
        point_csp_here(
            "frame-ancestors https://127.0.0.1:9000;",
            remote,
            "hub.example"
        ),
        "frame-ancestors https://hub.example;"
    );
    // Only that whole name and port.
    let others = "frame-ancestors http://127.0.0.1:90001 http://127.0.0.1:9000.evil \
                  http://127.0.0.1:900 http://localhost:9000";
    assert_eq!(point_csp_here(others, remote, "127.0.0.1:7801"), others);
}

#[test]
fn only_a_picture_view_is_a_picture_page() {
    assert!(is_picture_page(
        "pictures/0123456789abcdef0123456789abcdef/view"
    ));
    assert!(!is_picture_page("pictures/0123/view/x"));
    assert!(!is_picture_page("pictures/0123"));
    assert!(!is_picture_page("pictures//view"));
    assert!(!is_picture_page("sessions/x/view"));
}
