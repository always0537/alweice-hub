//! `GET /api/hub`, `POST /api/hub/stop`, and web files that come and go while the core runs.

mod common;

use std::fs;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{JSON, TestCore, req};
use hub_core::clock::SystemClock;
use hub_core::server::TestHooks;
use hub_core::startup::{self, CORE_FILE, ServeOptions};
use hub_platform::{FakePlatform, Platform};

const NOT_INSTALLED: &str = "Web app is not installed. Run alweice-hub web install.";

/// Signs in through the API and returns the `Cookie` header value.
fn sign_in(c: &TestCore, password: &str) -> String {
    c.set_password(password);
    let r = c.req(
        "POST",
        "/api/auth/login",
        &[JSON],
        Some(&format!(r#"{{"password":"{password}"}}"#)),
    );
    assert_eq!(r.status, 204, "{}", r.body);
    let set = r.header("set-cookie").unwrap();
    set.split(';').next().unwrap().to_string()
}

#[test]
fn hub_info_with_the_token_and_with_a_cookie() {
    let c = TestCore::start(&[]);
    let bearer = c.bearer();
    let expected = serde_json::json!({
        "api": hub_core::API_VERSION,
        "version": env!("CARGO_PKG_VERSION"),
        "pid": std::process::id(),
        "os": match hub_platform::host_os() {
            hub_platform::HostOs::Windows => "windows",
            hub_platform::HostOs::Linux => "linux",
        },
        "features": ["files", "files-manage", "files-transfer", "files-edit", "send-pictures", "plugins", "project-plugins", "plugin-updates", "plugin-settings"],
    });
    // No password yet: the token works, a request without anything is refused.
    let r = c.req("GET", "/api/hub", &[("Authorization", &bearer)], None);
    assert_eq!(r.status, 200);
    assert_eq!(r.json(), expected);
    let r = c.get("/api/hub");
    assert_eq!(r.status, 403);
    assert_eq!(r.code(), "NO_PASSWORD");

    let cookie = sign_in(&c, "a test password");
    let r = c.req("GET", "/api/hub", &[("Cookie", &cookie)], None);
    assert_eq!(r.status, 200);
    assert_eq!(r.json(), expected);
    let r = c.get("/api/hub");
    assert_eq!(r.status, 401);
}

#[test]
fn stop_with_a_cookie_is_refused_and_the_core_keeps_running() {
    let c = TestCore::start(&[]);
    let cookie = sign_in(&c, "a test password");
    let r = c.req(
        "POST",
        "/api/hub/stop",
        &[("Cookie", &cookie), JSON],
        Some("{}"),
    );
    assert_eq!(r.status, 403);
    assert_eq!(r.code(), "TOKEN_REQUIRED");
    assert_eq!(
        r.json()["error"]["message"],
        "This action is only available from the command line."
    );
    assert_eq!(c.get("/api/auth/state").status, 200);
}

#[test]
fn stop_with_the_token_and_a_cookie_counts_as_the_token() {
    let c = TestCore::start(&[]);
    let cookie = sign_in(&c, "a test password");
    let bearer = c.bearer();
    let r = c.req(
        "POST",
        "/api/hub/stop",
        &[("Cookie", &cookie), ("Authorization", &bearer), JSON],
        Some("{}"),
    );
    assert_eq!(r.status, 202);
}

#[test]
fn stop_keeps_the_request_checks() {
    let c = TestCore::start(&[]);
    let bearer = c.bearer();
    let r = c.req(
        "POST",
        "/api/hub/stop",
        &[
            ("Authorization", &bearer),
            ("Origin", "http://evil.example"),
            JSON,
        ],
        Some("{}"),
    );
    assert_eq!(r.status, 403);
    assert_eq!(r.code(), "CROSS_SITE");
    let r = c.req(
        "POST",
        "/api/hub/stop",
        &[("Authorization", &bearer), ("Content-Type", "text/plain")],
        Some("{}"),
    );
    assert_eq!(r.status, 415);
    let host = format!("evil.example:{}", c.port);
    let r = c.req(
        "POST",
        "/api/hub/stop",
        &[("Authorization", &bearer), ("Host", &host), JSON],
        Some("{}"),
    );
    assert_eq!(r.status, 421);
    // Nothing above stopped it.
    assert_eq!(c.get("/api/auth/state").status, 200);
}

/// A whole core (`startup::start`), stopped through the API.
#[test]
fn stop_with_the_token_ends_the_core_and_removes_core_json() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let rt = tokio::runtime::Runtime::new().unwrap();
    let platform = FakePlatform::new(dir.path());
    let running = rt
        .block_on(startup::start(
            ServeOptions {
                data_dir: data.clone(),
                port: Some(0),
                web_dir: dir.path().join("web"),
                home: None,
                search_path: None,
                hooks: TestHooks::default(),
                updater: Arc::new(common::updater::FakeUpdater::default()),
            },
            &platform,
            Arc::new(SystemClock),
        ))
        .unwrap();
    let port = running.port();
    let token = fs::read_to_string(data.join("token")).unwrap();
    assert!(data.join(CORE_FILE).exists());
    // Never triggered: only the API stops it.
    let never = platform.wait_for_shutdown();
    let serving = rt.spawn(running.run_until(never));

    let bearer = format!("Bearer {token}");
    let first = req(
        port,
        "POST",
        "/api/hub/stop",
        &[("Authorization", &bearer), JSON],
        Some("{}"),
    );
    assert_eq!(first.status, 202);
    assert_eq!(first.json(), serde_json::json!({}));

    let started = Instant::now();
    let result = rt.block_on(async { tokio::time::timeout(Duration::from_secs(3), serving).await });
    assert!(result.is_ok(), "still serving after 3 s");
    result.unwrap().unwrap().unwrap();
    assert!(started.elapsed() < Duration::from_secs(3));
    assert!(!data.join(CORE_FILE).exists());
    let log = fs::read_to_string(data.join("logs").join("core.log")).unwrap();
    assert!(log.contains(" INFO Stopped."), "{log}");
}

#[test]
fn stop_twice_is_202_both_times() {
    let c = TestCore::start(&[]);
    let bearer = c.bearer();
    for _ in 0..2 {
        let r = c.req(
            "POST",
            "/api/hub/stop",
            &[("Authorization", &bearer), JSON],
            Some("{}"),
        );
        assert_eq!(r.status, 202);
    }
}

#[test]
fn web_files_that_appear_and_disappear_count_from_the_next_request() {
    // The web folder does not exist when the core starts.
    let c = TestCore::start(&[]);
    let web = c.web_dir();
    fs::remove_dir_all(&web).unwrap();
    for path in ["/", "/agents", "/assets/x.js"] {
        let r = c.get(path);
        assert_eq!(r.status, 404, "{path}");
        assert_eq!(r.body, NOT_INSTALLED);
        assert_eq!(r.header("content-type"), Some("text/plain; charset=utf-8"));
    }
    assert_eq!(c.get("/api/auth/state").status, 200);

    fs::create_dir_all(web.join("assets")).unwrap();
    fs::write(web.join("index.html"), "<div id=\"app\"></div>").unwrap();
    fs::write(web.join("assets").join("x.js"), "console.log(2)").unwrap();
    let r = c.get("/");
    assert_eq!(r.status, 200);
    assert_eq!(r.body, "<div id=\"app\"></div>");
    let r = c.get("/assets/x.js");
    assert_eq!(r.status, 200);
    assert_eq!(r.body, "console.log(2)");

    fs::remove_dir_all(&web).unwrap();
    let r = c.get("/");
    assert_eq!(r.status, 404);
    assert_eq!(r.body, NOT_INSTALLED);
    assert_eq!(c.get("/api/auth/state").status, 200);
}
