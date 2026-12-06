//! `check_npm` asks HUB_TEST_NPM_URL in test builds. Tests must not change their own
//! environment, so the check runs in a copy of this test binary started with the variable set.
#![cfg(feature = "test-hooks")]

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Command, Stdio};

const HELPER_DIR: &str = "HUB_TEST_CHECK_NPM_HELPER_DIR";

#[test]
#[ignore]
fn helper_check() {
    let Some(dir) = std::env::var_os(HELPER_DIR).map(PathBuf::from) else {
        return;
    };
    let http = hub_core::update::http_client().unwrap();
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(hub_core::update::check_npm(&dir, &http));
}

/// Bound by the OS on 127.0.0.1, above 7800 (the user's real hub).
fn bind_above_7800() -> TcpListener {
    loop {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        if listener.local_addr().unwrap().port() > 7800 {
            return listener;
        }
    }
}

fn fake_registry(body: &'static str) -> String {
    let listener = bind_above_7800();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf);
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    format!("http://127.0.0.1:{port}/-/package/@alweice0537%2Falweice-hub/dist-tags")
}

fn run_helper(dir: &std::path::Path, url: Option<&str>) {
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    cmd.args(["--exact", "helper_check", "--ignored"])
        .env(HELPER_DIR, dir)
        .env_remove("HUB_TEST_NPM_URL")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(url) = url {
        cmd.env("HUB_TEST_NPM_URL", url);
    }
    assert!(cmd.status().unwrap().success());
}

#[test]
fn asks_the_test_registry() {
    let dir = tempfile::tempdir().unwrap();
    let url = fake_registry(r#"{"latest":"9.9.9"}"#);
    run_helper(dir.path(), Some(&url));
    let file = hub_core::update::read_update_file(dir.path());
    assert_eq!(file.latest.as_deref(), Some("9.9.9"));
}

#[test]
fn without_a_test_registry_asks_nobody() {
    let dir = tempfile::tempdir().unwrap();
    run_helper(dir.path(), None);
    let file = hub_core::update::read_update_file(dir.path());
    assert!(file.attempted_at.is_some());
    assert_eq!(file.latest, None);
    let log = std::fs::read_to_string(dir.path().join("logs").join("hub.log")).unwrap();
    assert!(log.contains("update check: npm: no test registry"), "{log}");
}
