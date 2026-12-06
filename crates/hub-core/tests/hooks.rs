//! The HUB_TEST_PANIC_FILE and HUB_TEST_HANG_FILE switches, as the desktop app uses the server
//! (`allow_stop: false`). Tests must not change their own environment, so each case runs this
//! test binary again as a child process with the variable set, and that child runs the
//! `child_*` test (ignored in normal runs).
#![cfg(feature = "test-hooks")]

use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use hub_core::{ForeignKind, Probe, ServeOptions, probe, serve};
use hub_platform::{FakeState, Platform};

fn run_child(test: &str, var: &str, value: &Path) {
    let out = Command::new(std::env::current_exe().unwrap())
        .args([
            test,
            "--exact",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(var, value)
        .env("HUB_UPDATE_CHECK", "off")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && stdout.contains("1 passed"),
        "{test} failed:\n{stdout}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn file_from(var: &str) -> std::path::PathBuf {
    std::env::var_os(var)
        .map(Into::into)
        .unwrap_or_else(|| panic!("run through the parent test, which sets {var}"))
}

async fn start(dir: &Path) -> (Arc<Platform>, hub_core::RunningServer) {
    let platform = Arc::new(Platform::fake(
        FakeState::new(dir.join("home")).with_data_dir(dir.to_path_buf()),
    ));
    let server = serve(
        ServeOptions {
            port: 0,
            data_dir: dir.to_path_buf(),
            allow_stop: false,
            update_check: false,
        },
        platform.clone(),
    )
    .await
    .unwrap();
    (platform, server)
}

#[test]
fn panic_file_panics_the_task_once() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("panic");
    std::fs::write(&file, b"").unwrap();
    run_child("child_panic_file", "HUB_TEST_PANIC_FILE", &file);
    assert!(!file.exists());
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "run by panic_file_panics_the_task_once"]
async fn child_panic_file() {
    let file = file_from("HUB_TEST_PANIC_FILE");
    let dir = tempfile::tempdir().unwrap();
    let (platform, server) = start(dir.path()).await;
    let ended = tokio::time::timeout(Duration::from_secs(5), server.task)
        .await
        .expect("the task did not end");
    assert!(ended.unwrap_err().is_panic());
    assert!(!file.exists());

    let (_, again) = start(dir.path()).await;
    let answer = probe(&platform, again.port, Duration::from_secs(2), dir.path()).await;
    assert!(matches!(answer, Probe::Running(_)), "{answer:?}");
    assert!(!again.task.is_finished());
}

#[test]
fn hang_file_hangs_while_it_exists() {
    let dir = tempfile::tempdir().unwrap();
    run_child(
        "child_hang_file",
        "HUB_TEST_HANG_FILE",
        &dir.path().join("hang"),
    );
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "run by hang_file_hangs_while_it_exists"]
async fn child_hang_file() {
    let file = file_from("HUB_TEST_HANG_FILE");
    let dir = tempfile::tempdir().unwrap();
    let (platform, server) = start(dir.path()).await;
    let timeout = Duration::from_secs(2);
    let answer = probe(&platform, server.port, timeout, dir.path()).await;
    assert!(matches!(answer, Probe::Running(_)), "{answer:?}");

    std::fs::write(&file, b"").unwrap();
    assert_eq!(
        probe(&platform, server.port, timeout, dir.path()).await,
        Probe::Foreign(ForeignKind::Timeout)
    );
    std::fs::remove_file(&file).unwrap();
    let answer = probe(&platform, server.port, timeout, dir.path()).await;
    assert!(matches!(answer, Probe::Running(_)), "{answer:?}");
}
