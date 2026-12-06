//! The HTTP server and the probe, on real 127.0.0.1 ports chosen by the OS.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use hub_core::http::{self, HttpError};
use hub_core::{ForeignKind, Probe, RunningServer, ServeError, ServeOptions, probe, serve};
use hub_platform::{FakeState, Platform};

fn platform(dir: &Path) -> Arc<Platform> {
    Arc::new(Platform::fake(
        FakeState::new(dir.join("home")).with_data_dir(dir.to_path_buf()),
    ))
}

async fn start(allow_stop: bool) -> (tempfile::TempDir, Arc<Platform>, RunningServer) {
    let dir = tempfile::tempdir().unwrap();
    let p = platform(dir.path());
    let server = serve(
        ServeOptions {
            port: 0,
            data_dir: dir.path().to_path_buf(),
            allow_stop,
        },
        p.clone(),
    )
    .await
    .unwrap();
    (dir, p, server)
}

/// Sends `head` (request line and headers, without the final blank line) and returns the status
/// code and the body.
fn raw(port: u16, head: &str) -> (u16, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    write!(s, "{head}\r\nConnection: close\r\n\r\n").unwrap();
    let mut text = String::new();
    let _ = s.read_to_string(&mut text);
    let code = text
        .split_whitespace()
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or_else(|| panic!("no status in {text:?}"));
    let body = text
        .split_once("\r\n\r\n")
        .map(|(_, b)| b.to_string())
        .unwrap_or_default();
    (code, body)
}

async fn get_hub(p: &Platform, port: u16) -> Result<http::HttpResponse, HttpError> {
    http::request(p, port, "GET", "/api/hub", &[], Duration::from_secs(2)).await
}

async fn post_stop(p: &Platform, port: u16) -> Result<http::HttpResponse, HttpError> {
    http::request(
        p,
        port,
        "POST",
        "/api/hub/stop",
        &[("x-alweice-hub-stop", "1")],
        Duration::from_secs(3),
    )
    .await
}

fn closed_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

#[tokio::test(flavor = "multi_thread")]
async fn api_hub_reports_six_fields() {
    let (dir, p, server) = start(true).await;
    let response = get_hub(&p, server.port).await.unwrap();
    assert_eq!(response.status, 200);
    let v: serde_json::Value = serde_json::from_slice(&response.body).unwrap();
    let obj = v.as_object().unwrap();
    assert_eq!(obj.len(), 6, "{v}");
    assert_eq!(v["name"], "alweice-hub");
    assert_eq!(v["version"], "0.2.0");
    assert_eq!(v["api"], 1);
    assert_eq!(v["pid"], std::process::id());
    assert_eq!(v["dataDir"], dir.path().to_string_lossy().as_ref());
    assert!(!v["execPath"].as_str().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn foreign_host_is_forbidden() {
    let (_dir, _p, server) = start(true).await;
    let port = server.port;
    let (code, body) = tokio::task::spawn_blocking(move || {
        raw(port, "GET /api/hub HTTP/1.1\r\nHost: evil.example.com")
    })
    .await
    .unwrap();
    assert_eq!(code, 403);
    assert_eq!(body, r#"{"error":"forbidden"}"#);
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_routes_are_404() {
    let (_dir, p, server) = start(true).await;
    let r = http::request(&p, server.port, "GET", "/nope", &[], Duration::from_secs(2))
        .await
        .unwrap();
    assert_eq!(r.status, 404);
    assert_eq!(r.body, br#"{"error":"not found"}"#);
    let r = http::request(
        &p,
        server.port,
        "POST",
        "/api/hub",
        &[],
        Duration::from_secs(2),
    )
    .await
    .unwrap();
    assert_eq!(r.status, 404);
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_needs_the_header_and_no_foreign_origin() {
    let (_dir, p, server) = start(true).await;
    let port = server.port;
    let r = http::request(
        &p,
        port,
        "POST",
        "/api/hub/stop",
        &[],
        Duration::from_secs(2),
    )
    .await
    .unwrap();
    assert_eq!(r.status, 403);
    assert_eq!(get_hub(&p, port).await.unwrap().status, 200);

    let (code, _) = tokio::task::spawn_blocking(move || {
        raw(
            port,
            &format!(
                "POST /api/hub/stop HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://evil.example.com\r\nx-alweice-hub-stop: 1\r\nContent-Length: 0"
            ),
        )
    })
    .await
    .unwrap();
    assert_eq!(code, 403);
    assert_eq!(get_hub(&p, port).await.unwrap().status, 200);

    let r = post_stop(&p, port).await.unwrap();
    assert_eq!(r.status, 202);
    assert!(r.body.is_empty());
    tokio::time::timeout(Duration::from_secs(3), server.task)
        .await
        .expect("the server did not stop within 3 s")
        .unwrap();
    // The listener is gone now; a repeated stop either reaches nobody or gets 202 again.
    match post_stop(&p, port).await {
        Ok(r) => assert_eq!(r.status, 202),
        Err(e) => assert_eq!(e, HttpError::Refused),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn repeated_stop_gets_202() {
    let (_dir, p, server) = start(true).await;
    // Two stops on one keep-alive connection would race the shutdown; send them back to back on
    // separate connections while the first is still being answered.
    let (a, b) = tokio::join!(post_stop(&p, server.port), post_stop(&p, server.port));
    for r in [a, b] {
        match r {
            Ok(r) => assert_eq!(r.status, 202),
            Err(e) => assert!(matches!(e, HttpError::Refused | HttpError::Reset), "{e:?}"),
        }
    }
    tokio::time::timeout(Duration::from_secs(3), server.task)
        .await
        .expect("the server did not stop within 3 s")
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_route_absent_without_allow_stop() {
    let (_dir, p, server) = start(false).await;
    assert_eq!(post_stop(&p, server.port).await.unwrap().status, 404);
    assert_eq!(get_hub(&p, server.port).await.unwrap().status, 200);
    assert!(!server.task.is_finished());
}

#[tokio::test(flavor = "multi_thread")]
async fn odd_request_target_does_not_end_the_server() {
    let (_dir, p, server) = start(true).await;
    let port = server.port;
    let (code, _) = tokio::task::spawn_blocking(move || {
        raw(
            port,
            &format!("GET http://%zz/ HTTP/1.1\r\nHost: 127.0.0.1:{port}"),
        )
    })
    .await
    .unwrap();
    eprintln!("odd request target answered with {code}");
    assert!(!(200..300).contains(&code), "{code}");
    assert_eq!(get_hub(&p, port).await.unwrap().status, 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn second_bind_is_addr_in_use() {
    let (dir, p, server) = start(true).await;
    let again = serve(
        ServeOptions {
            port: server.port,
            data_dir: dir.path().to_path_buf(),
            allow_stop: true,
        },
        p,
    )
    .await;
    assert!(matches!(again, Err(ServeError::AddrInUse)));
}

#[tokio::test(flavor = "multi_thread")]
async fn port_zero_gets_a_real_port() {
    let (_dir, _p, server) = start(true).await;
    assert_ne!(server.port, 0);
    TcpStream::connect(("127.0.0.1", server.port)).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn probe_finds_its_own_core() {
    let (dir, p, server) = start(true).await;
    match probe(&p, server.port, Duration::from_secs(2), dir.path()).await {
        Probe::Running(info) => {
            assert_eq!(info.version, "0.2.0");
            assert_eq!(info.api, 1);
            assert_eq!(info.pid, std::process::id());
            assert!(!info.exec_path.is_empty());
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn probe_other_data_dir_is_foreign() {
    let (_dir, p, server) = start(true).await;
    let other = tempfile::tempdir().unwrap();
    assert_eq!(
        probe(&p, server.port, Duration::from_secs(2), other.path()).await,
        Probe::Foreign(ForeignKind::Other)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn probe_refused() {
    let dir = tempfile::tempdir().unwrap();
    let p = platform(dir.path());
    let port = closed_port();
    let started = Instant::now();
    let result = probe(&p, port, Duration::from_secs(2), dir.path()).await;
    let elapsed = started.elapsed();
    eprintln!("timing: probe_refused {} ms", elapsed.as_millis());
    assert_eq!(result, Probe::Stopped);
    assert!(elapsed < Duration::from_millis(200), "{elapsed:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn probe_silent_listener_is_timeout() {
    let dir = tempfile::tempdir().unwrap();
    let p = platform(dir.path());
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let held: Vec<TcpStream> = listener.incoming().take(1).filter_map(Result::ok).collect();
        std::thread::sleep(Duration::from_secs(5));
        drop(held);
    });
    let started = Instant::now();
    let result = probe(&p, port, Duration::from_secs(2), dir.path()).await;
    let elapsed = started.elapsed();
    assert_eq!(result, Probe::Foreign(ForeignKind::Timeout));
    assert!(
        elapsed >= Duration::from_millis(1900) && elapsed < Duration::from_secs(4),
        "{elapsed:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn probe_closing_listener_is_reset() {
    let dir = tempfile::tempdir().unwrap();
    let p = platform(dir.path());
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().take(1) {
            drop(stream);
        }
    });
    assert_eq!(
        probe(&p, port, Duration::from_secs(2), dir.path()).await,
        Probe::Foreign(ForeignKind::Reset)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn probe_other_json_is_foreign() {
    let dir = tempfile::tempdir().unwrap();
    let p = platform(dir.path());
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        if let Some(Ok(mut s)) = listener.incoming().next() {
            let mut buf = [0u8; 1024];
            let _ = s.read(&mut buf);
            let body = r#"{"name":"something-else"}"#;
            let _ = write!(
                s,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    assert_eq!(
        probe(&p, port, Duration::from_secs(2), dir.path()).await,
        Probe::Foreign(ForeignKind::Other)
    );
}
