use axum::http::header::{self, HeaderMap, HeaderValue};

use super::*;
use crate::machines::tests::{harness, row};
use crate::state::tests::state_with;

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
        ("X-Alweice-Services", "the-browsers"),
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
        "x-alweice-services",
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
    for (rest, expected) in [
        ("sessions", Launching::Start),
        ("sessions/S1/resume", Launching::Start),
        ("sessions/S1/take-over", Launching::TakeOver),
        ("terminals", Launching::Start),
        ("terminals/T1/start", Launching::Start),
        ("terminals/T1/take-over", Launching::TakeOver),
    ] {
        assert!(launching(&Method::POST, rest) == Some(expected), "{rest}");
        assert!(launching(&Method::GET, rest).is_none(), "{rest}");
    }
    for rest in [
        "sessions/import",
        "sessions/S1",
        "sessions/S1/prompts",
        "sessions/S1/resume/x",
        "agents/S1/resume",
        "terminals/T1",
        "terminals/T1/resume",
        "terminals/T1/start/x",
        "sessions/S1/start",
    ] {
        assert!(launching(&Method::POST, rest).is_none(), "{rest}");
    }
    let session = Some((Kind::Session, "S1"));
    let terminal = Some((Kind::Terminal, "T1"));
    assert_eq!(started_of("sessions/S1"), session);
    assert_eq!(started_of("sessions/S1/queue/p1"), session);
    assert_eq!(started_of("terminals/T1/socket"), terminal);
    assert_eq!(started_of("terminals/T1/take-over"), terminal);
    for rest in ["sessions", "terminals", "agents/A1/sessions"] {
        assert_eq!(started_of(rest), None, "{rest}");
    }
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
fn only_marked_paths_are_sockets() {
    let rules = PathRules::new(vec![hub_base::paths::PathRule {
        socket: true,
        ..hub_base::paths::PathRule::new(hub_base::paths::PathMatch::Segments(&[
            "api", "things", "*", "socket",
        ]))
    }]);
    let request = |method: Method, upgrades: bool| {
        let mut request = Request::new(Body::empty());
        *request.method_mut() = method;
        if upgrades {
            let websocket = HeaderValue::from_static("websocket");
            request.headers_mut().insert(header::UPGRADE, websocket);
        }
        request
    };
    let marked = "things/t1/socket";
    let upgrade = request(Method::GET, true);
    assert!(takes_a_socket(&rules, &upgrade, marked, marked));
    for (rest, raw) in [
        ("things/t1", "things/t1"),
        ("others/t1/socket", "others/t1/socket"),
        ("things/t1/socket", "things/t1%2Fsocket"),
        ("things/a/b/socket", "things/a%2Fb/socket"),
    ] {
        assert!(!takes_a_socket(&rules, &upgrade, rest, raw), "{raw}");
    }
    for other in [request(Method::GET, false), request(Method::POST, true)] {
        assert!(!takes_a_socket(&rules, &other, marked, marked));
    }
}

#[test]
fn an_offline_machine_answers_its_last_list_of_terminals() {
    let cache = |text: &str| Some(text.to_string());
    let kept = r#"{"terminals":[{"id":"T1","name":"One"}],"later":1}"#;
    let list = |cache, flag| offline_list(Kind::Terminal, cache, flag);
    assert_eq!(
        list(cache(kept), "offline"),
        json!({"terminals": [{"id": "T1", "name": "One"}], "offline": true})
    );
    assert_eq!(
        list(cache(kept), "incompatible"),
        json!({"terminals": [{"id": "T1", "name": "One"}], "incompatible": true})
    );
    let none = json!({"terminals": [], "offline": true});
    for broken in ["not json", "[]", r#"{"terminals":7}"#, r#"{"sessions":[]}"#] {
        assert_eq!(list(cache(broken), "offline"), none, "{broken}");
    }
    assert_eq!(list(None, "offline"), none);
}

#[test]
fn only_the_two_lists_are_answered_offline() {
    assert_eq!(listed_at(&Method::GET, "sessions"), Some(Kind::Session));
    assert_eq!(listed_at(&Method::GET, "terminals"), Some(Kind::Terminal));
    assert_eq!(listed_at(&Method::POST, "terminals"), None);
    assert_eq!(listed_at(&Method::GET, "terminals/options"), None);
}

type Seen = std::sync::Arc<std::sync::Mutex<Vec<(String, Option<String>)>>>;

async fn remote_that_gives_a_launch(seen: Seen) -> u16 {
    let app = Router::new().fallback(move |req: Request| async move {
        let path = req.uri().path().to_string();
        let shown = req.headers().get(LAUNCH_HEADER);
        let shown = shown.map(|launch| launch.to_str().unwrap().to_string());
        let starts = req.method() == Method::POST && path == "/api/sessions";
        seen.lock().unwrap().push((path, shown));
        let launch = starts.then_some([(LAUNCH_HEADER, "S1:the-launch")]);
        (StatusCode::FAILED_DEPENDENCY, launch, Json(json!({})))
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await });
    port
}

#[tokio::test]
async fn every_request_about_a_session_shows_its_launch() {
    let seen = Seen::default();
    let port = remote_that_gives_a_launch(seen.clone()).await;
    let h = harness(Vec::new());
    let host = format!("127.0.0.1:{port}");
    let route = Route::Up {
        base: format!("http://{host}"),
        host,
        token: "a token".to_string(),
    };
    h.machines.connect_for_test(row("m1", 1), route).await;
    let state = state_with(&h, std::sync::Arc::default()).await;
    for (method, rest, shown) in [
        ("POST", "sessions/S1/prompts", None),
        ("POST", "sessions", None),
        ("POST", "sessions/S1/interrupt", Some("the-launch")),
        ("DELETE", "sessions/S1/queue/p1", Some("the-launch")),
        ("POST", "sessions/S1/resume", Some("the-launch")),
        ("GET", "sessions/S1/items", Some("the-launch")),
        ("POST", "sessions/S2/interrupt", None),
    ] {
        let path = Path(("m1".to_string(), rest.to_string()));
        let request = Request::builder()
            .method(method)
            .uri(format!("/api/machines/m1/api/{rest}"))
            .body(Body::from("{}"))
            .unwrap();
        let answer = forward(State(state.clone()), Ok(path), request).await;
        assert_eq!(answer.status(), StatusCode::FAILED_DEPENDENCY, "{rest}");
        assert!(!answer.headers().contains_key(LAUNCH_HEADER), "{rest}");
        let last = seen.lock().unwrap().last().cloned();
        let shown = shown.map(str::to_string);
        assert_eq!(last, Some((format!("/api/{rest}"), shown)));
    }
}
