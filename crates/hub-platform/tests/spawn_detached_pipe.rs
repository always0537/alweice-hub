//! A caller whose stdout is a pipe must see the pipe close as soon as it exits, even while the
//! process it started with `spawn_detached` keeps running.

use std::io::Read;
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
    let mut stdout = parent.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stdout.read_to_string(&mut text);
        let _ = tx.send(text);
    });

    let text = match rx.recv_timeout(Duration::from_secs(10)) {
        Ok(text) => text,
        Err(_) => {
            let _ = platform.processes.kill_force(parent.id());
            let _ = parent.wait();
            // The child pid is unknown here (stdout was never read to the end); the child sleeps
            // only 20 s and exits by itself.
            panic!("the parent's stdout did not reach EOF within 10 s");
        }
    };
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
