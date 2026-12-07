//! `install_lock`: one holder per folder; free again when the holder drops it or is killed.
//!
//! The tests run one at a time: on Linux a process spawned by one test holds copies of every open
//! file until it starts its program, and a copy of another test's lock file keeps that lock
//! taken for that moment.

use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::sync::{Mutex, MutexGuard};

use hub_client::install_lock::{self, BUSY, LOCK_FILE, LockError};

const HELPER_ENV: &str = "HUB_TEST_HELPER";

static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(|e| e.into_inner())
}

#[test]
fn second_acquire_is_busy_until_the_first_is_dropped() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let first = install_lock::acquire(dir.path()).unwrap();
    let second = install_lock::acquire(dir.path()).unwrap_err();
    assert!(matches!(second, LockError::Busy), "{second:?}");
    assert_eq!(
        second.to_string(),
        "Another install or uninstall is running. Try again when it finishes."
    );
    assert_eq!(second.to_string(), BUSY);
    drop(first);
    install_lock::acquire(dir.path()).unwrap();
}

#[test]
fn creates_a_missing_folder() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let nested = dir.path().join("a").join("b");
    let _guard = install_lock::acquire(&nested).unwrap();
    assert!(nested.join(LOCK_FILE).is_file());
}

#[test]
fn other_folders_do_not_share_the_lock() {
    let _serial = serial();
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    let _a = install_lock::acquire(a.path()).unwrap();
    let _b = install_lock::acquire(b.path()).unwrap();
}

/// Run by `lock_is_free_after_the_holder_is_killed` in a child process: takes the lock, says so,
/// and holds it. Does nothing in a normal test run.
#[test]
fn helper_hold_lock() {
    let Ok(value) = std::env::var(HELPER_ENV) else {
        return;
    };
    let Some(dir) = value.strip_prefix("hold-lock:") else {
        return;
    };
    let _guard = install_lock::acquire(std::path::Path::new(dir)).unwrap();
    println!("locked");
    use std::io::Write;
    std::io::stdout().flush().unwrap();
    std::thread::sleep(std::time::Duration::from_secs(30));
}

#[test]
fn lock_is_free_after_the_holder_is_killed() {
    let _serial = serial();
    let dir = tempfile::tempdir().unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["helper_hold_lock", "--exact", "--nocapture"])
        .env(HELPER_ENV, format!("hold-lock:{}", dir.path().display()))
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let locked = BufReader::new(stdout)
        .lines()
        .map_while(Result::ok)
        .any(|line| line.trim_end().ends_with("locked"));
    if !locked {
        let _ = child.kill();
        let _ = child.wait();
        panic!("the helper never took the lock");
    }
    let busy = install_lock::acquire(dir.path()).unwrap_err();
    assert!(matches!(busy, LockError::Busy), "{busy:?}");
    child.kill().unwrap();
    // On Windows the lock goes away when the handle closes, after the process has ended.
    child.wait().unwrap();
    install_lock::acquire(dir.path()).unwrap();
}
