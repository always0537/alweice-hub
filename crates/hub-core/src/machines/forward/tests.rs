use axum::http::header::{self, HeaderMap, HeaderValue};

use super::*;
use crate::rules::path_rules;

fn is_forwarded(rest: &str) -> bool {
    super::is_forwarded(path_rules(), rest)
}

fn is_browser_only(rest: &str) -> bool {
    super::is_browser_only(path_rules(), rest)
}

fn policy_of(rest: &str, host: &str) -> HeaderValue {
    super::policy_of(path_rules(), rest, host)
}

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
        "launches",
        "hub-requests",
        "hub-requests/01J",
        "sessions/01J/mail",
        "sessions/01J/mail/",
        "sessions//mail",
    ] {
        assert!(!is_forwarded(rest), "{rest}");
    }
    for rest in [
        "hub",
        "sessions",
        "sessions/01J/messages",
        "sessions/mail",
        "sessions/mail/items",
        "sessions/01J/mails",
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
        "hub-requestsx",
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
        ("quotas/x/allow-extra", "quotas/x/allow-extra"),
        ("quotas/x/allow-extra", "quotas/x/allow%2Dextra"),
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
        "quotas",
        "sessions/x/sign-in",
        "filesystem",
    ] {
        assert!(!is_browser_only(rest), "{rest}");
    }
}

#[test]
fn prompt_paths() {
    // Decoded, as sent: either being one is enough.
    for (rest, raw) in [
        ("agents/prompts", "agents/prompts"),
        ("agents/x/prompt", "agents/x/prompt"),
        ("agents/prompts", "agents/%70rompts"),
        ("agents/x/prompt", "%61gents/x/prompt"),
        ("agents/x/prompt", "agents/x%2Fprompt"),
        // One segment as sent, two once decoded.
        ("agents/x/y/prompt", "agents/x%2Fy/prompt"),
    ] {
        assert!(is_browser_only(rest) || is_browser_only(raw), "{raw}");
        assert!(is_forwarded(rest) && is_forwarded(raw), "{raw}");
    }
    for rest in ["agents", "agents/x", "agents/x/prompts", "agents/prompt"] {
        assert!(!is_browser_only(rest), "{rest}");
    }
}

#[test]
fn plugin_paths() {
    // Decoded, as sent: either being one is enough.
    for (rest, raw) in [
        ("plugins", "plugins"),
        ("plugins/jobs", "plugins/jobs"),
        ("plugins/hub", "plugins/hub"),
        ("plugins/outside/x", "plugins/outside/x"),
        ("plugins/project", "plugins/project"),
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
        ("X-Alweice-Launch", "the-browsers"),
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
        "x-alweice-launch",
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
        ("Content-Security-Policy-Report-Only", "default-src 'none'"),
        ("Location", "/api/hub/stop"),
        ("Refresh", "0;url=/"),
        ("Clear-Site-Data", "\"cookies\""),
        ("Service-Worker-Allowed", "/"),
        ("NEL", "{}"),
        ("Report-To", "{}"),
        ("Reporting-Endpoints", "x"),
        ("Strict-Transport-Security", "max-age=1"),
        ("Alt-Svc", "h2"),
        ("X-Alweice-Launch", "S1:secret"),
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
        "content-security-policy",
        "content-security-policy-report-only",
        "location",
        "refresh",
        "clear-site-data",
        "service-worker-allowed",
        "nel",
        "report-to",
        "reporting-endpoints",
        "strict-transport-security",
        "alt-svc",
        "x-alweice-launch",
    ] {
        assert!(!out.contains_key(gone), "{gone}: {out:?}");
    }
    assert_eq!(out[header::CACHE_CONTROL], "no-store");
    assert_eq!(out[header::CONTENT_TYPE], "text/html; charset=utf-8");
    assert_eq!(out[header::CONTENT_LENGTH], "5");
    assert_eq!(out["x-content-type-options"], "nosniff");
}

#[test]
fn starts_and_take_overs_give_launches() {
    for rest in ["sessions", "sessions/S1/resume", "sessions/S1/take-over"] {
        assert!(is_launch(&Method::POST, rest), "{rest}");
        assert!(!is_launch(&Method::GET, rest), "{rest}");
    }
    for rest in [
        "sessions/import",
        "sessions/S1",
        "sessions/S1/prompts",
        "sessions/S1/resume/x",
        "agents/S1/resume",
    ] {
        assert!(!is_launch(&Method::POST, rest), "{rest}");
    }
    assert_eq!(session_of("sessions/S1"), Some("S1"));
    assert_eq!(session_of("sessions/S1/queue/p1"), Some("S1"));
    assert_eq!(session_of("sessions"), None);
    assert_eq!(session_of("agents/A1/sessions"), None);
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
fn a_policy_is_the_one_this_core_gives_its_own() {
    let host = "hub.example";
    let policy = |rest: &str| policy_of(rest, host).to_str().unwrap().to_string();
    let picture = policy("pictures/0123456789abcdef0123456789abcdef/view");
    assert!(picture.starts_with("sandbox allow-scripts;"), "{picture}");
    assert!(
        picture.contains("frame-ancestors http://hub.example https://hub.example"),
        "{picture}"
    );
    assert!(policy("files/raw").contains("img-src http://hub.example https://hub.example"));
    assert_eq!(policy("attachments/x.png"), "sandbox; default-src 'none'");
    for other in ["hub", "pictures/x", "pictures/x/view/y", "files/raw/x", "x"] {
        assert_eq!(policy(other), OPAQUE.to_str().unwrap(), "{other}");
    }
}
