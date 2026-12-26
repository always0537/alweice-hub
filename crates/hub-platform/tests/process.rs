//! Process queries against real processes: this test executable and copies of it.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use hub_platform::systemd_quote_exec;

const HELPER_ENV: &str = "HUB_TEST_HELPER";

/// With `HUB_TEST_HELPER=sleep` (and this test's name as the filter) the executable sleeps.
#[test]
fn helper_sleep() {
    if std::env::var(HELPER_ENV).as_deref() != Ok("sleep") {
        return;
    }
    std::thread::sleep(Duration::from_secs(30));
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

#[test]
fn this_process_started_a_moment_ago() {
    let p = hub_platform::native();
    let started = p.process_started_at(std::process::id()).unwrap();
    let now = now_ms();
    assert!(started <= now + 1000, "{started} is after {now}");
    assert!(now - started < 60_000, "started {} ms ago", now - started);
    // The same value every time.
    assert_eq!(p.process_started_at(std::process::id()), Some(started));
}

#[test]
fn an_exited_process_has_no_start_time() {
    let p = hub_platform::native();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["no_test_has_this_name", "--exact"])
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let pid = child.id();
    child.wait().unwrap();
    // A reused pid would be another process with another start time; mostly it is gone.
    if p.is_alive(pid) {
        eprintln!("pid {pid} was reused at once");
        return;
    }
    assert_eq!(p.process_started_at(pid), None);
}

#[test]
fn terminate_ends_a_process_and_a_second_call_is_fine() {
    let p = hub_platform::native();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["helper_sleep", "--exact"])
        .env(HELPER_ENV, "sleep")
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let pid = child.id();
    assert!(p.is_alive(pid));
    let started = p.process_started_at(pid).unwrap();
    let mine = p.process_started_at(std::process::id()).unwrap();
    assert!(started >= mine, "a child starts after its parent");
    p.terminate(pid).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while child.try_wait().unwrap().is_none() {
        assert!(Instant::now() < deadline, "still running");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!p.is_alive(pid));
    p.terminate(pid).unwrap();
}

#[test]
fn systemd_exec_quoting() {
    assert_eq!(systemd_quote_exec("/opt/a b/hub"), r#""/opt/a b/hub""#);
    assert_eq!(systemd_quote_exec("/h/100%"), r#""/h/100%%""#);
    assert_eq!(systemd_quote_exec("/h/$HOME"), r#""/h/$$HOME""#);
    assert_eq!(systemd_quote_exec(r"/h/a\b"), r#""/h/a\\b""#);
    assert_eq!(systemd_quote_exec(r#"/h/"q""#), r#""/h/\"q\"""#);
    assert_eq!(systemd_quote_exec(r#"/x y/%$\""#), r#""/x y/%%$$\\\"""#);
}

#[test]
fn has_console_window_does_not_fail() {
    // Under `cargo test` there may or may not be a console; only that it answers.
    let _ = hub_platform::has_console_window();
}

#[test]
fn this_computer_has_a_name() {
    let name = hub_platform::native().computer_name().unwrap();
    assert!(!name.is_empty() && !name.contains(['.', '\0']), "{name:?}");
}
