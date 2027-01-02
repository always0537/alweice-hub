use std::sync::Arc;

use axum::http::header::{self, HeaderMap, HeaderValue};
use hub_base::paths::{PathMatch, PathRule, Upload};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::super::tests::{Harness, harness, m1, row};
use super::*;
use crate::machines::MachineState;
use crate::messages::tests::{FakeInbox, FakeSight, in_sight};
use crate::messages::{InSight, Reach};
use crate::service_tools::tests::{FakeCalls, a_service};
use crate::state::tests::{answer_of, browser, refused, state_with};
use crate::testing::remote::{Answer, FakeRemote, Seen as Heard, serve};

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

struct Fixture {
    h: Harness,
    state: MachinesState,
}

impl Fixture {
    async fn new() -> Fixture {
        let h = harness(vec![row("m1", 1)]);
        let mut state = state_with(&h, Arc::default()).await;
        let files = |path, upload| PathRule {
            forward: Forward::BrowserOnly,
            upload,
            ..PathRule::new(path)
        };
        state.rules = PathRules::new(vec![
            files(PathMatch::Prefix("/api/files/"), Upload::No),
            files(
                PathMatch::Exact("/api/files/upload"),
                Upload::LocalAndForwarded,
            ),
            files(
                PathMatch::Exact("/api/files/edit"),
                Upload::LocalAndForwarded,
            ),
        ]);
        Fixture { h, state }
    }

    async fn reaching(
        respond: impl Fn(&Heard, usize) -> Answer + Send + Sync + 'static,
    ) -> (Fixture, FakeRemote) {
        let (f, remote) = (Fixture::new().await, serve(respond).await);
        f.h.connect_to("m1", &remote).await;
        (f, remote)
    }

    async fn pass(&self, method: &str, rest: &str, more: &[(&str, &str)], body: Body) -> Response {
        let path = format!("/api/machines/m1/api/{rest}");
        let mut request = Request::builder().method(method).uri(&path);
        for (name, value) in more {
            request = request.header(*name, *value);
        }
        let mut request = request.body(body).unwrap();
        request.extensions_mut().insert(browser().unwrap().0);
        let decoded = rest.split('?').next().unwrap().to_string();
        let path = Ok(Path((m1(), decoded)));
        forward(State(self.state.clone()), path, request).await
    }

    async fn get(&self, rest: &str) -> (u16, Value) {
        answer_of(self.pass("GET", rest, &[], Body::empty()).await).await
    }

    async fn put(&self, rest: &str, body: &[u8]) -> (u16, Value) {
        let length = body.len().to_string();
        let headers = [
            ("Content-Length", length.as_str()),
            ("Content-Type", "application/octet-stream"),
            ("X-Alweice-Upload", "1"),
            ("Origin", "http://127.0.0.1:7801"),
            ("Cookie", "alweice_session_7801=abc"),
        ];
        let body = Body::from(body.to_vec());
        answer_of(self.pass("PUT", rest, &headers, body).await).await
    }

    fn is(&self) -> (MachineState, Option<Reason>) {
        let view = self.h.view("m1");
        (view.state, view.reason)
    }

    async fn set_cache(&self, cache: Option<&'static str>) {
        let set = "UPDATE machines SET sessions_cache = ?1 WHERE id = 'm1'";
        let done = self.h.db.call(move |c| c.execute(set, [cache]));
        assert_eq!(done.await, Ok(1));
    }
}

const OFFLINE: (MachineState, Option<Reason>) = (MachineState::Offline, Some(Reason::HubMissing));

fn machine_offline() -> (u16, Value) {
    let message = "This machine is offline. Reconnect it first.";
    refused(503, "MACHINE_OFFLINE", message)
}

const UNAUTHORIZED: (u16, &str) = (
    401,
    r#"{"error":{"code":"UNAUTHORIZED","message":"Sign in first."}}"#,
);

#[tokio::test]
async fn a_new_remote_token_is_read_and_the_request_sent_again() {
    let (f, remote) = Fixture::reaching(|_, before| match before {
        0 => Answer::json(UNAUTHORIZED.0, UNAUTHORIZED.1),
        _ => {
            let mut answer = Answer::json(200, r#"{"pid":1}"#);
            let cookie = ("set-cookie", "a=b".to_string());
            answer.headers.push(cookie);
            answer
        }
    })
    .await;
    f.h.machines.set_token_for_test(&m1(), "new-token");
    let body = Body::from(r#"{"same":"body"}"#);
    let answer = f.pass("POST", "hub", &[], body).await;
    assert_eq!(answer.headers().get(header::SET_COOKIE), None);
    assert_eq!(answer_of(answer).await, (200, json!({"pid": 1})));
    let seen = remote.seen_at("/api/hub");
    assert_eq!(seen.len(), 2, "{seen:?}");
    assert_eq!(seen[0].body, r#"{"same":"body"}"#);
    assert_eq!(seen[1].body, seen[0].body);
    assert_eq!(seen[1].header("authorization"), Some("Bearer new-token"));
    assert_eq!(f.is(), (MachineState::Connected, None));
}

#[tokio::test]
async fn a_remote_that_keeps_refusing_takes_the_machine_offline() {
    let no_password = r#"{"error":{"code":"NO_PASSWORD","message":"Set a password first."}}"#;
    let locked = r#"{"error":{"code":"LOCKED","message":"The Hub is locked."}}"#;
    for (status, body) in [UNAUTHORIZED, (403, no_password), (423, locked)] {
        for (new_token, tries) in [(Some("new-token"), 2), (None, 1)] {
            let (f, remote) = Fixture::reaching(move |_, _| Answer::json(status, body)).await;
            if let Some(token) = new_token {
                f.h.machines.set_token_for_test(&m1(), token);
            }
            assert_eq!(f.get("hub").await, machine_offline(), "{status}");
            assert_eq!(remote.seen_at("/api/hub").len(), tries, "{status}");
            assert_eq!(f.is(), OFFLINE, "{status}");
            let last = f.h.states().pop().unwrap();
            let offline = ("offline".to_string(), Some("hub_missing".to_string()));
            assert_eq!(last, offline, "{status}");
        }
    }
}

const CACHE: &str = r#"{"sessions":[{"id":"01JREMOTE","title":"Cached"}],"seq":42,"run":"01JRUN"}"#;

#[tokio::test]
async fn an_offline_machine_answers_its_list_from_the_cache() {
    let f = Fixture::new().await;
    f.set_cache(Some(CACHE)).await;
    let cached = json!([{"id": "01JREMOTE", "title": "Cached"}]);
    let list = |sessions: Value| {
        let list = json!({"sessions": sessions, "seq": 0, "run": "", "offline": true});
        (200, list)
    };
    assert_eq!(f.get("sessions").await, list(cached));
    for other in ["agents", "sessions/01JREMOTE"] {
        assert_eq!(f.get(other).await, machine_offline(), "{other}");
    }
    for nothing in [None, Some("not json")] {
        f.set_cache(nothing).await;
        assert_eq!(f.get("sessions").await, list(json!([])), "{nothing:?}");
    }
}

#[tokio::test]
async fn an_incompatible_machine_answers_its_list_from_the_cache() {
    let f = Fixture::new().await;
    let connected =
        f.h.machines
            .connect_for_test(row("m1", 1), Route::Incompatible);
    connected.await;
    f.set_cache(Some(CACHE)).await;
    let cached = json!([{"id": "01JREMOTE", "title": "Cached"}]);
    let list = json!({"sessions": cached, "seq": 0, "run": "", "incompatible": true});
    assert_eq!(f.get("sessions").await, (200, list));
    let answer = f.pass("POST", "sessions", &[], Body::from("{}")).await;
    let (status, body) = answer_of(answer).await;
    let code = body["error"]["code"].as_str();
    assert_eq!((status, code), (409, Some("MACHINE_INCOMPATIBLE")));
}

const REFUSED_ONCE_SENT: [&str; 2] = ["files/upload?path=%2Fx&conflict=fail", "files/edit"];

fn path_of(rest: &str) -> String {
    format!("/api/{}", rest.split('?').next().unwrap())
}

#[tokio::test]
async fn a_refused_upload_or_save_is_not_sent_again() {
    for rest in REFUSED_ONCE_SENT {
        let refusing = |_: &Heard, _| Answer::json(UNAUTHORIZED.0, UNAUTHORIZED.1);
        let (f, remote) = Fixture::reaching(refusing).await;
        f.h.machines.set_token_for_test(&m1(), "new-token");
        let (status, body) = f.put(rest, b"abc").await;
        let code = body["error"]["code"].as_str();
        assert_eq!((status, code), (424, Some("MACHINE_UNREACHABLE")), "{rest}");
        assert_eq!(remote.seen_at(&path_of(rest)).len(), 1, "{rest}");
        assert_eq!(f.is(), (MachineState::Connected, None), "{rest}");
    }
}

#[tokio::test]
async fn a_refused_upload_without_a_new_token_takes_the_machine_offline() {
    for rest in REFUSED_ONCE_SENT {
        let refusing = |_: &Heard, _| Answer::json(UNAUTHORIZED.0, UNAUTHORIZED.1);
        let (f, remote) = Fixture::reaching(refusing).await;
        assert_eq!(f.put(rest, b"abc").await, machine_offline(), "{rest}");
        assert_eq!(remote.seen_at(&path_of(rest)).len(), 1, "{rest}");
        assert_eq!(f.is(), OFFLINE, "{rest}");
    }
}

#[tokio::test]
async fn an_upload_is_streamed_to_a_remote_with_its_length() {
    let (f, remote) = Fixture::reaching(|_, _| Answer::json(200, "{}")).await;
    let body: Vec<u8> = (0..200 * 1024).map(|i| b'a' + (i % 26) as u8).collect();
    let answer = f.put("files/upload?path=%2Fx&conflict=fail", &body).await;
    assert_eq!(answer, (200, json!({})));
    let seen = remote.seen_at("/api/files/upload");
    assert_eq!(seen.len(), 1, "{seen:?}");
    let seen = &seen[0];
    assert_eq!(seen.method, "PUT");
    assert_eq!(seen.header("content-length"), Some("204800"));
    assert_eq!(seen.header("transfer-encoding"), None);
    assert!(seen.body.as_bytes() == body);
    assert_eq!(seen.header("x-alweice-via"), Some("browser"));
    assert_eq!(seen.header("x-alweice-upload"), Some("1"));
    let bearer = format!("Bearer {}", remote.token);
    assert_eq!(seen.header("authorization"), Some(bearer.as_str()));
    assert_eq!(seen.header("origin"), None);
    assert_eq!(seen.header("cookie"), None);
    assert_eq!(seen.query.as_deref(), Some("path=%2Fx&conflict=fail"));
}

#[tokio::test]
async fn a_browsers_read_goes_out_marked_with_the_remote_token() {
    let (f, remote) = Fixture::reaching(|_, _| Answer::json(200, "{}")).await;
    let cookie = ("Cookie", "alweice_session_7801=abc");
    for (route, method, query, body) in [
        ("list", "GET", "?path=%2Fx", ""),
        ("stat", "POST", "", r#"{"paths":["/x"]}"#),
        ("content", "GET", "?path=%2Fx", ""),
        ("raw", "GET", "?path=%2Fx", ""),
    ] {
        let rest = format!("files/{route}{query}");
        for headers in [&[cookie][..], &[cookie, ("X-Alweice-Via", "evil")]] {
            let answer = f.pass(method, &rest, headers, Body::from(body)).await;
            assert_eq!(answer.status(), StatusCode::OK, "{route}");
        }
        let seen = remote.seen_at(&format!("/api/files/{route}"));
        assert_eq!(seen.len(), 2, "{route}");
        for seen in seen {
            let headers = seen.headers.iter();
            let via: Vec<&str> = headers
                .filter(|(name, _)| name == "x-alweice-via")
                .map(|(_, value)| value.as_str())
                .collect();
            assert_eq!(via, ["browser"], "{route}");
            let bearer = format!("Bearer {}", remote.token);
            assert_eq!(seen.header("authorization"), Some(bearer.as_str()));
            assert_eq!(seen.header("cookie"), None, "{route}");
            assert_eq!(seen.method, method);
        }
    }
}

async fn cut_off_after(answer: &'static [u8]) -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            head.push(stream.read_u8().await.unwrap());
        }
        stream.write_all(answer).await.unwrap();
    });
    port
}

#[tokio::test]
async fn a_file_cut_off_at_the_remote_is_short_here() {
    let port = cut_off_after(
        b"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\n\
          Content-Length: 1000\r\n\r\n0123456789",
    )
    .await;
    let f = Fixture::new().await;
    let route = crate::testing::rig::route_to(port, "t");
    f.h.machines.connect_for_test(row("m1", 1), route).await;
    let rest = "files/download?path=%2Fx";
    let answer = f.pass("GET", rest, &[], Body::empty()).await;
    assert_eq!(answer.status(), StatusCode::OK);
    assert_eq!(answer.headers()[header::CONTENT_LENGTH], "1000");
    let body = axum::body::to_bytes(answer.into_body(), usize::MAX).await;
    assert!(body.is_err(), "{body:?}");
}

const STARTS: [&str; 3] = [
    "POST /api/sessions",
    "POST /api/sessions/S1/resume",
    "POST /api/sessions/S1/mail",
];
const TAKE_OVER: &str = "POST /api/sessions/S1/take-over";

async fn asked_by_each_start(f: &Fixture, remote: &FakeRemote) -> Vec<(String, Option<String>)> {
    let there = InSight {
        reach: Reach::Ended,
        on: Some(m1()),
        ..in_sight("S1", 1)
    };
    let sight = FakeSight {
        seen: vec![in_sight("MING", 2), there],
        handed: None,
    };
    f.state.set_sight(Arc::new(sight));
    f.state.set_inbox(Arc::new(FakeInbox::default()));
    let post = async |rest: &str| {
        let answer = f.pass("POST", rest, &[], Body::from("{}")).await;
        assert_eq!(answer.status(), StatusCode::OK, "{rest}");
    };
    post("sessions").await;
    post("sessions/S1/resume").await;
    let mail = json!({"session": "S1", "text": "hi"});
    let messages = &f.state.messages;
    let sent = messages.call("MING", "send_message", mail, "").await;
    let delivered = "Delivered to the session.".to_string();
    assert_eq!(sent, hub_live::tool::ToolOutcome::Ok(delivered));
    post("sessions/S1/take-over").await;
    let seen = remote.seen().into_iter();
    seen.map(|seen| {
        let number = seen.header(SERVICES_HEADER).map(str::to_string);
        (format!("{} {}", seen.method, seen.path), number)
    })
    .collect()
}

fn without_a_list() -> Vec<(String, Option<String>)> {
    let all = STARTS.into_iter().chain([TAKE_OVER]);
    all.map(|asked| (asked.to_string(), None)).collect()
}

async fn answering_lists(list: fn() -> Answer) -> (Fixture, FakeRemote) {
    let respond = move |seen: &Heard, _| match seen.method.as_str() {
        "PUT" => list(),
        _ => Answer::json(200, r#"{"id":"S1"}"#),
    };
    Fixture::reaching(respond).await
}

fn taken() -> Answer {
    Answer::json(204, "")
}

#[tokio::test]
async fn the_list_is_sent_before_each_start() {
    let (f, remote) = answering_lists(taken).await;
    let calls = FakeCalls::giving(a_service());
    f.state.services.set_calls(Arc::new(calls));
    let asked = asked_by_each_start(&f, &remote).await;

    let seen = remote.seen().into_iter();
    let lists: Vec<Heard> = seen.filter(|seen| seen.method == "PUT").collect();
    let list: Value = serde_json::from_str(&lists[0].body).unwrap();
    assert_eq!(list, json!({ "services": a_service() }));
    let number = hub_base::auth::sha256_hex(&lists[0].body);
    let mut expected = Vec::new();
    for start in STARTS {
        expected.push((format!("PUT /api/service-tools/{number}"), None));
        expected.push((start.to_string(), Some(number.clone())));
    }
    expected.push((TAKE_OVER.to_string(), None));
    assert_eq!(asked, expected);
}

#[tokio::test]
async fn nothing_is_sent_when_it_is_of_no_use() {
    let (f, remote) = answering_lists(taken).await;
    let no_tools = FakeCalls::giving(Vec::new());
    f.state.services.set_calls(Arc::new(no_tools));
    assert_eq!(asked_by_each_start(&f, &remote).await, without_a_list());

    let (f, remote) = answering_lists(taken).await;
    let calls = FakeCalls::giving(a_service());
    f.state.services.set_calls(Arc::new(calls));
    let older = ["files", "request-replies", "service-tools"];
    f.h.machines.set_features_for_test(&m1(), &older);
    assert_eq!(asked_by_each_start(&f, &remote).await, without_a_list());
}

#[tokio::test]
async fn a_list_not_taken_does_not_keep_a_session_from_starting() {
    for list in [|| Answer::json(500, "{}"), Answer::cut_off] {
        let (f, remote) = answering_lists(list).await;
        let calls = FakeCalls::giving(a_service());
        f.state.services.set_calls(Arc::new(calls));
        let mut asked = asked_by_each_start(&f, &remote).await;
        asked.retain(|(asked, _)| !asked.starts_with("PUT"));
        assert_eq!(asked, without_a_list());
        let line = "Machine box-m1 did not take the list of the services' tools";
        assert_eq!(f.h.log_text().matches(line).count(), STARTS.len());
    }
}
