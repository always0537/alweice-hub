//! Checking npm for a newer version: the core's schedule, `status` and `_update-check`. The
//! registry is a fake on 127.0.0.1 (HUB_TEST_NPM_URL).
#![cfg(feature = "test-hooks")]

mod common;

use std::time::Duration;

use common::{Hub, Reply, fake_registry, first_line, update_json, wait_until};

#[test]
fn run_checks_within_35_seconds() {
    let hub = Hub::checking();
    let url = fake_registry(Reply::Respond("200 OK", r#"{"latest":"9.9.9"}"#));
    let mut child = hub.spawn(
        None,
        &["run", "--port", &hub.port_str()],
        &[("HUB_TEST_NPM_URL", &url)],
    );
    assert!(first_line(&mut child).contains("Alweice Hub"));
    let found = wait_until(Duration::from_secs(35), || {
        update_json(&hub.data_dir)["latest"] == "9.9.9"
    });
    assert!(
        found,
        "update.json: {}\nlog: {}",
        update_json(&hub.data_dir),
        hub.log()
    );
}

#[test]
fn run_with_checks_off_never_checks() {
    let hub = Hub::new();
    let url = fake_registry(Reply::Respond("200 OK", r#"{"latest":"9.9.9"}"#));
    let mut child = hub.spawn(
        None,
        &["run", "--port", &hub.port_str()],
        &[("HUB_TEST_NPM_URL", &url)],
    );
    assert!(first_line(&mut child).contains("Alweice Hub"));
    std::thread::sleep(Duration::from_secs(35));
    assert!(
        update_json(&hub.data_dir).get("attemptedAt").is_none(),
        "{}",
        update_json(&hub.data_dir)
    );
    assert!(!hub.log().contains("update check:"), "{}", hub.log());
}
