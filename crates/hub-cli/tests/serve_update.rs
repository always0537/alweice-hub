#![cfg(feature = "test-hooks")]

mod common;

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use common::{Core, DataDir, exe_at, http, put_installed, update_env};
use hub_client::testing::fake_release::FakeRelease;
use hub_client::testing::signer::TestSigner;
use serde_json::{Value, json};

fn ended(port: u16, bearer: &str, limit: Duration) -> Value {
    let deadline = Instant::now() + limit;
    loop {
        let r = http(
            port,
            "GET",
            "/api/hub/update",
            &[("Authorization", bearer)],
            None,
        );
        assert_eq!(r.status, 200, "{}", r.body);
        let state = r.json();
        if state != json!({"status":"running"}) {
            return state;
        }
        assert!(Instant::now() < deadline, "still running after {limit:?}");
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn wait_gone(path: &Path, limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    while path.exists() {
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    true
}

#[test]
fn the_core_updates_its_own_data_folder() {
    let data = DataDir::new();
    let d = data.path();
    let installed = put_installed(&d, Some("0.0.1"));
    fs::write(d.join("bin").join("VERSION"), "0.0.1\n").unwrap();
    let signer = TestSigner::from_seed([1; 32]);
    let server = FakeRelease::start();
    update_env::point_at(&installed, &server, &signer);
    update_env::publish(&server, &signer, "0.0.1", false, &[]);
    let home = tempfile::tempdir().unwrap();

    let mut cmd = exe_at(&installed);
    cmd.args(["serve", "--data-dir", d.to_str().unwrap(), "--port", "0"])
        .env("HUB_TEST_RELEASE_BASE", server.base())
        .env("HUB_TEST_NO_SYSTEMD", "1")
        .env("HOME", home.path())
        .env("USERPROFILE", home.path());
    let core = Core::start(cmd);
    let token = fs::read_to_string(d.join("token")).unwrap();
    let bearer = format!("Bearer {}", token.trim());

    let r = http(
        core.port,
        "POST",
        "/api/hub/update",
        &[
            ("Authorization", &bearer),
            ("Content-Type", "application/json"),
        ],
        Some("{}"),
    );
    assert_eq!(r.status, 202, "{}", r.body);
    assert_eq!(
        ended(core.port, &bearer, Duration::from_secs(30)),
        json!({"status":"up_to_date","version":"0.0.1"})
    );
    assert!(wait_gone(
        &d.join("update-result.json"),
        Duration::from_secs(5)
    ));
    assert!(!home.path().join(".alweice-hub").exists());
}
