use std::convert::Infallible;

use axum::body::Bytes;
use futures_util::stream;
use tokio::time::Instant;

use super::*;
use crate::rig::Rig;
use crate::testing::JSON;

fn body(chunks: usize, every: Duration, ends: bool, left: Arc<Mutex<usize>>) -> Body {
    *left.lock().unwrap() = chunks;
    Body::from_stream(stream::unfold(left, move |left| async move {
        if *left.lock().unwrap() == 0 {
            if ends {
                return None;
            }
            std::future::pending::<()>().await;
        }
        tokio::time::sleep(every).await;
        *left.lock().unwrap() -= 1;
        Some((Ok::<_, Infallible>(Bytes::from_static(b"x")), left))
    }))
}

#[tokio::test(start_paused = true)]
async fn a_refused_body_is_read_to_its_end() {
    let left = Arc::default();
    let start = Instant::now();
    read_away(body(3, Duration::ZERO, true, Arc::clone(&left))).await;
    assert_eq!(*left.lock().unwrap(), 0);
    assert!(start.elapsed() < REFUSED_IDLE, "{:?}", start.elapsed());
}

#[tokio::test(start_paused = true)]
async fn a_refused_body_gone_quiet_is_let_go() {
    let left = Arc::default();
    let start = Instant::now();
    read_away(body(1, Duration::ZERO, false, Arc::clone(&left))).await;
    assert_eq!(*left.lock().unwrap(), 0);
    let took = start.elapsed();
    assert!(took >= REFUSED_IDLE && took < REFUSED_LIMIT, "{took:?}");
}

#[tokio::test(start_paused = true)]
async fn a_refused_body_that_goes_on_is_let_go() {
    let left = Arc::default();
    let start = Instant::now();
    read_away(body(1000, REFUSED_IDLE / 2, true, Arc::clone(&left))).await;
    assert!(*left.lock().unwrap() > 0);
    let took = start.elapsed();
    assert!(
        took >= REFUSED_LIMIT && took < REFUSED_LIMIT + REFUSED_IDLE,
        "{took:?}"
    );
}

async fn ask(app: &Router, method: &str, path: &str) -> (StatusCode, serde_json::Value) {
    let mut req = Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, "127.0.0.1:7801")
        .header(header::AUTHORIZATION, "Bearer the-token");
    if method != "GET" {
        req = req.header(header::CONTENT_TYPE, "application/json");
    }
    let resp = app
        .clone()
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    assert_eq!(resp.headers()[header::CONTENT_TYPE], "application/json");
    let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, serde_json::from_slice(&body).unwrap())
}

#[tokio::test]
async fn layers_answer_json_404_and_405() {
    let dir = tempfile::tempdir().unwrap();
    let config = crate::CoreConfig {
        home: None,
        data_dir: dir.path().to_path_buf(),
        clock: Arc::new(crate::clock::SystemClock),
        token: "the-token".to_string(),
        proxy_origins: Vec::new(),
        askpass_exe: Default::default(),
        computer_name: "test".to_string(),
        search_path: None,
    };
    let auth = AuthState::new(
        7801,
        config,
        crate::Db::new(rusqlite::Connection::open_in_memory().unwrap()),
        crate::log::Log::new(dir.path()),
        crate::BaseHooks::default(),
    );
    let routes = Router::new().route("/api/x", axum::routing::get(|| async { "x" }));
    let app = layers(routes, auth, PathRules::new(Vec::new()), false, None);

    for (method, path, status, error) in [
        (
            "GET",
            "/api/nope",
            StatusCode::NOT_FOUND,
            ApiError::not_found(),
        ),
        (
            "POST",
            "/api/x",
            StatusCode::METHOD_NOT_ALLOWED,
            ApiError::method_not_allowed(),
        ),
        (
            "GET",
            "/other",
            StatusCode::NOT_FOUND,
            ApiError::not_found(),
        ),
    ] {
        let (got, body) = ask(&app, method, path).await;
        assert_eq!(got, status, "{method} {path}");
        assert_eq!(body["error"]["code"], error.code, "{method} {path}");
    }
}

#[tokio::test]
async fn a_chunked_body_over_64_kib_is_413() {
    let rig = Rig::new();
    let send = async |chunks: usize| {
        let chunk = Bytes::from("x".repeat(16 * 1024));
        let chunks = vec![Ok::<_, Infallible>(chunk); chunks];
        let body = Body::from_stream(stream::iter(chunks));
        rig.app.req("POST", auth::LOGIN_PATH, &[JSON], body).await
    };
    let r = send(4).await;
    assert_eq!((r.status, r.code().as_str()), (400, "BAD_REQUEST"));
    let r = send(5).await;
    assert_eq!(r.status, 413, "{}", r.body);
    assert_eq!(r.code(), "PAYLOAD_TOO_LARGE");
}

#[tokio::test]
async fn every_response_has_the_csp() {
    let rig = Rig::new();
    let csp = "default-src 'self'; img-src 'self' https: data: blob:; frame-ancestors 'none'";
    let host = format!("evil.example:{}", rig.app.port);
    for (method, path, headers, status) in [
        ("GET", auth::STATE_PATH, vec![], 200),
        ("GET", "/", vec![], 200),
        ("GET", "/api/nope", vec![], 401),
        ("GET", "/", vec![("Host", host.as_str())], 421),
        ("OPTIONS", "/", vec![], 405),
        ("POST", "/api/x", vec![], 415),
    ] {
        let r = rig.app.req(method, path, &headers, "").await;
        assert_eq!(r.status, status, "{method} {path}");
        assert_eq!(r.all("content-security-policy"), [csp], "{method} {path}");
        assert_eq!(r.header("access-control-allow-origin"), None);
    }
}
