//! A caller whose stdout is a pipe must see the pipe close as soon as it exits, even while the
//! process it started with `spawn_detached` keeps running.
//!
//! The test executable is its own helper: run again with `HUB_TEST_HELPER=spawn-parent` and the
//! filter `helper_spawn_parent`, it starts itself once more (filter `helper_sleep3`, which
//! inherits the variable) with `spawn_detached`, prints the child's pid and exits. Without the
//! variable both helpers return at once.

use std::ffi::OsString;
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const HELPER_ENV: &str = "HUB_TEST_HELPER";

fn helper_action() -> Option<String> {
    std::env::var(HELPER_ENV).ok().filter(|v| !v.is_empty())
}

#[test]
fn helper_spawn_parent() {
    if helper_action().as_deref() != Some("spawn-parent") {
        return;
    }
    let exe = std::env::current_exe().unwrap();
    let args: Vec<OsString> = ["helper_sleep3", "--exact", "--test-threads=1"]
        .iter()
        .map(OsString::from)
        .collect();
    let cwd = std::env::temp_dir();
    let pid = hub_platform::native()
        .spawn_detached(&exe, &args, &cwd, &[])
        .unwrap();
    println!("child={pid}");
}

#[test]
fn helper_sleep3() {
    if helper_action().is_none() {
        return;
    }
    std::thread::sleep(Duration::from_secs(3));
}

fn child_pid(output: &str) -> Option<u32> {
    // The test harness may print `test helper_spawn_parent ... ` on the same line.
    let rest = &output[output.find("child=")? + "child=".len()..];
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

#[test]
fn pipe_closes_when_the_caller_exits_while_the_detached_child_lives() {
    let platform = hub_platform::native();
    let mut parent = Command::new(std::env::current_exe().unwrap())
        .args([
            "helper_spawn_parent",
            "--exact",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(HELPER_ENV, "spawn-parent")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let stdout = parent.stdout.take().unwrap();
    // Lines arrive one by one, so the child's pid is known even when EOF never comes.
    let (tx, rx) = mpsc::channel::<Option<String>>();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            let _ = tx.send(Some(line));
        }
        let _ = tx.send(None);
    });

    let deadline = Instant::now() + Duration::from_secs(20);
    let exited_at = loop {
        if parent.try_wait().unwrap().is_some() {
            break Instant::now();
        }
        assert!(Instant::now() < deadline, "the helper parent did not exit");
        std::thread::sleep(Duration::from_millis(10));
    };

    let mut text = String::new();
    let eof = loop {
        let left = (exited_at + Duration::from_secs(1)).saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(Some(line)) => {
                text.push_str(&line);
                text.push('\n');
            }
            Ok(None) => break true,
            Err(_) => break false,
        }
    };
    let pid = child_pid(&text).unwrap_or_else(|| panic!("no child pid in {text:?}"));
    let alive = platform.is_alive(pid);
    platform.terminate(pid).unwrap();
    assert!(
        eof,
        "the caller's stdout did not reach EOF within 1 s of its exit"
    );
    assert!(
        alive,
        "the detached child {pid} had already exited, so the test proves nothing"
    );
}
