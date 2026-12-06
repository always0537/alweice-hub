//! A caller whose stdout is a pipe must see the pipe close as soon as it exits, even while the
//! process it started with `spawn_detached` keeps running.

use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use hub_platform::Platform;

const HELPER_ENV: &str = "HUB_SPAWN_HELPER";

fn helper_mode() -> bool {
    std::env::var_os(HELPER_ENV).is_some_and(|v| !v.is_empty())
}

#[test]
#[ignore]
fn helper_child() {
    if !helper_mode() {
        return;
    }
    std::thread::sleep(Duration::from_secs(20));
}

#[test]
#[ignore]
fn helper_parent() {
    if !helper_mode() {
        return;
    }
    let exe = std::env::current_exe().unwrap();
    let args: Vec<String> = ["--exact", "helper_child", "--ignored"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let pid = Platform::native()
        .processes
        .spawn_detached(&exe, &args)
        .unwrap();
    println!("child={pid}");
}

fn child_pid(output: &str) -> Option<u32> {
    output
        .lines()
        .find_map(|line| line.trim().strip_prefix("child="))
        .and_then(|pid| pid.trim().parse().ok())
}

#[test]
fn pipe_closes_while_detached_child_lives() {
    let platform = Platform::native();
    let started = Instant::now();
    let mut parent = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "helper_parent", "--ignored", "--nocapture"])
        .env(HELPER_ENV, "1")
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

    let mut text = String::new();
    let deadline = started + Duration::from_secs(10);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(Some(line)) => {
                text.push_str(&line);
                text.push('\n');
            }
            Ok(None) => break,
            Err(_) => {
                if let Some(pid) = child_pid(&text) {
                    let _ = platform.processes.kill_force(pid);
                }
                let _ = platform.processes.kill_force(parent.id());
                let _ = parent.wait();
                panic!("the parent's stdout did not reach EOF within 10 s");
            }
        }
    }
    let elapsed = started.elapsed();
    eprintln!("timing: spawn_detached_pipe_eof {} ms", elapsed.as_millis());
    let _ = parent.wait();

    let pid = child_pid(&text).unwrap_or_else(|| panic!("no child pid in {text:?}"));
    let alive = platform.processes.is_alive(pid);
    platform.processes.kill_force(pid).unwrap();
    assert!(
        alive,
        "the detached child {pid} had already exited, so the test proves nothing"
    );
}
