//! `spawn_grouped` against real processes: a child, and a grandchild it starts.

use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use hub_platform::{ProcessGroup, spawn_grouped};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

/// A child that prints `ready`, then (with `pid_file`) starts a grandchild sleeping 60 seconds
/// and writes its pid to `pid_file`, then sleeps 60 seconds itself.
#[cfg(windows)]
fn sleeper(pid_file: Option<&Path>) -> Command {
    let mut script = String::from("Write-Output ready; ");
    if let Some(file) = pid_file {
        script.push_str(&format!(
            "$p = Start-Process -FilePath ping -ArgumentList '-n','61','127.0.0.1' \
             -NoNewWindow -PassThru; Set-Content -Encoding ascii -Path '{}' -Value $p.Id; ",
            file.display()
        ));
    }
    script.push_str("Start-Sleep -Seconds 60");
    let mut cmd = Command::new("powershell");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", &script]);
    cmd
}

#[cfg(unix)]
fn sleeper(pid_file: Option<&Path>) -> Command {
    let mut cmd = Command::new("/bin/sh");
    match pid_file {
        Some(file) => {
            cmd.args([
                "-c",
                "echo ready; sleep 60 & echo $! > \"$1\"; sleep 60",
                "sh",
            ])
            .arg(file);
        }
        None => {
            cmd.args(["-c", "echo ready; sleep 60"]);
        }
    }
    cmd
}

/// Waits up to 5 seconds for `pid` to be gone.
fn gone_within_5s(pid: u32) -> bool {
    let platform = hub_platform::native();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if !platform.is_alive(pid) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The pid written to `file`, waiting up to 10 seconds for it.
fn read_pid(file: &Path) -> u32 {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(text) = std::fs::read_to_string(file)
            && let Ok(pid) = text.trim().parse()
        {
            return pid;
        }
        assert!(Instant::now() < deadline, "no pid in {}", file.display());
        std::thread::sleep(Duration::from_millis(50));
    }
}

async fn first_line(child: &mut tokio::process::Child) -> String {
    let stdout = child.stdout.take().unwrap();
    let mut line = String::new();
    BufReader::new(stdout).read_line(&mut line).await.unwrap();
    line.trim().to_string()
}

#[tokio::test]
async fn spawns_and_kills_the_group() {
    let mut cmd = sleeper(None);
    cmd.stdout(Stdio::piped());
    let (mut child, group) = spawn_grouped(cmd).unwrap();
    let pid = child.id().unwrap();
    assert_eq!(first_line(&mut child).await, "ready");
    group.kill();
    // Reap it, so a Linux zombie does not count as alive.
    let _ = tokio::time::timeout(Duration::from_secs(5), child.wait()).await;
    assert!(gone_within_5s(pid), "child {pid} still runs");
}

#[tokio::test]
async fn kill_takes_grandchildren_too() {
    let dir = tempfile::tempdir().unwrap();
    let pid_file = dir.path().join("grandchild.pid");
    let mut cmd = sleeper(Some(&pid_file));
    cmd.stdout(Stdio::piped());
    let (mut child, group) = spawn_grouped(cmd).unwrap();
    let pid = child.id().unwrap();
    assert_eq!(first_line(&mut child).await, "ready");
    let grandchild = read_pid(&pid_file);
    assert!(hub_platform::native().is_alive(grandchild));
    group.kill();
    let _ = tokio::time::timeout(Duration::from_secs(5), child.wait()).await;
    assert!(gone_within_5s(pid), "child {pid} still runs");
    assert!(
        gone_within_5s(grandchild),
        "grandchild {grandchild} still runs"
    );
}

#[tokio::test]
async fn missing_program_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let cmd = Command::new(dir.path().join("no-such-program"));
    let err = spawn_grouped(cmd)
        .err()
        .expect("spawning a missing program fails");
    assert_eq!(err.kind(), std::io::ErrorKind::NotFound, "{err}");
}

#[test]
fn process_group_is_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<ProcessGroup>();
}
