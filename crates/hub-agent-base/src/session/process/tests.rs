use std::path::{Path, PathBuf};
use std::time::Instant;

use hub_platform::testing::{CliScript, write_recording_cli};
use serde_json::json;

use super::*;

/// On a slow Windows CI machine PowerShell can take several seconds just to start.
const WAIT: Duration = Duration::from_secs(30);

fn fake_cli(dir: &Path, script: CliScript) -> PathBuf {
    write_recording_cli(dir, "agent", &script).unwrap()
}

#[cfg(windows)]
fn exits_at_once() -> Command {
    let mut cmd = Command::new("cmd");
    cmd.args(["/d", "/c", "exit /b 0"]);
    cmd
}

#[cfg(unix)]
fn exits_at_once() -> Command {
    let mut cmd = Command::new("/bin/sh");
    cmd.args(["-c", "exit 0"]);
    cmd
}

#[cfg(windows)]
fn copies_stdin() -> Command {
    let script = "[Console]::OpenStandardInput().CopyTo([Console]::OpenStandardOutput())";
    let mut cmd = Command::new("powershell");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", script]);
    cmd
}

#[cfg(unix)]
fn copies_stdin() -> Command {
    Command::new("cat")
}

#[cfg(windows)]
fn leaves_a_grandchild() -> Command {
    let script = "$p = Start-Process -FilePath ping -ArgumentList '-n','61','127.0.0.1' \
                  -NoNewWindow -PassThru; [Console]::Out.Write(\"`n$($p.Id)`n\"); exit 0";
    let mut cmd = Command::new("powershell");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", script]);
    cmd
}

#[cfg(unix)]
fn leaves_a_grandchild() -> Command {
    let mut cmd = Command::new("/bin/sh");
    cmd.args(["-c", "sleep 60 & echo $!; exit 0"]);
    cmd
}

fn a_line_the_pipes_cannot_hold() -> serde_json::Value {
    json!({"pictures": "x".repeat(1_000_000)})
}

fn line(got: LineOrExit) -> serde_json::Value {
    match got {
        LineOrExit::Line(value) => value,
        LineOrExit::Exited(info) => panic!("exited: {info:?}"),
    }
}

fn exited(got: LineOrExit) -> ExitInfo {
    match got {
        LineOrExit::Exited(info) => info,
        LineOrExit::Line(value) => panic!("a line: {value}"),
    }
}

#[tokio::test]
async fn next_line_survives_being_cancelled() {
    const LINES: usize = 200;
    let dir = tempfile::tempdir().unwrap();
    let pad = "p".repeat(4000);
    let cli = fake_cli(
        dir.path(),
        CliScript {
            stdout: (0..LINES)
                .map(|n| json!({"n": n, "pad": pad}).to_string())
                .collect(),
            ..CliScript::default()
        },
    );
    let mut proc = StdioProcess::spawn(Command::new(&cli)).unwrap();
    let mut got = Vec::new();
    got.push(proc.next_line().await.unwrap());
    let mut cancelled = 0;
    while cancelled < 20 {
        tokio::select! {
            biased;
            _ = tokio::time::sleep(Duration::from_millis(1)) => cancelled += 1,
            line = proc.next_line() => got.push(line.unwrap()),
        }
    }
    while got.len() < LINES {
        got.push(proc.next_line().await.expect("a line"));
    }
    for (n, value) in got.iter().enumerate() {
        assert_eq!(value, &json!({"n": n, "pad": pad}), "line {n}");
    }
    proc.close_stdin();
    assert_eq!(proc.next_line().await, None);
}

#[tokio::test]
async fn send_to_an_exited_process_is_exited() {
    let dir = tempfile::tempdir().unwrap();
    let cli = fake_cli(dir.path(), CliScript::default());
    let mut proc = StdioProcess::spawn(Command::new(&cli)).unwrap();
    proc.close_stdin();
    assert_eq!(
        proc.send_line(&json!({"id": 1})).await,
        Err(DriverError::Exited)
    );
    proc.wait_exit().await;
    assert_eq!(
        proc.send_line(&json!({"id": 2})).await,
        Err(DriverError::Exited)
    );

    let mut proc = StdioProcess::spawn(exits_at_once()).unwrap();
    let exit = tokio::time::timeout(WAIT, proc.wait_exit())
        .await
        .expect("wait_exit within WAIT");
    assert_eq!(exit.code, Some(0));
    let send = tokio::time::timeout(WAIT, proc.send_line(&json!({"id": 3})))
        .await
        .expect("send_line does not hang");
    assert_eq!(send, Err(DriverError::Exited));
}

#[tokio::test]
async fn next_line_or_exit_survives_being_cancelled() {
    const LINES: usize = 200;
    let dir = tempfile::tempdir().unwrap();
    let pad = "p".repeat(4000);
    let cli = fake_cli(
        dir.path(),
        CliScript {
            stdout: (0..LINES)
                .map(|n| json!({"n": n, "pad": pad}).to_string())
                .collect(),
            ..CliScript::default()
        },
    );
    let mut proc = StdioProcess::spawn(Command::new(&cli)).unwrap();
    let mut got = Vec::new();
    got.push(line(proc.next_line_or_exit().await));
    let mut cancelled = 0;
    while cancelled < 20 {
        tokio::select! {
            biased;
            _ = tokio::time::sleep(Duration::from_millis(1)) => cancelled += 1,
            next = proc.next_line_or_exit() => got.push(line(next)),
        }
    }
    while got.len() < LINES {
        let next = tokio::time::timeout(WAIT, proc.next_line_or_exit())
            .await
            .expect("a line within WAIT");
        got.push(line(next));
    }
    for (n, value) in got.iter().enumerate() {
        assert_eq!(value, &json!({"n": n, "pad": pad}), "line {n}");
    }
    proc.close_stdin();
    let exit = tokio::time::timeout(WAIT, proc.next_line_or_exit())
        .await
        .expect("the exit within WAIT");
    let info = exited(exit);
    assert_eq!(info.code, Some(0));
    assert_eq!(
        proc.next_line_or_exit().await,
        LineOrExit::Exited(info.clone())
    );
    assert_eq!(proc.wait_exit().await, info);
}

#[tokio::test]
async fn next_line_or_exit_sees_the_exit_past_a_grandchild() {
    let mut proc = StdioProcess::spawn(leaves_a_grandchild()).unwrap();
    let next = tokio::time::timeout(WAIT, proc.next_line_or_exit());
    let grandchild = line(next.await.expect("the pid within WAIT"));
    let grandchild = u32::try_from(grandchild.as_u64().unwrap()).unwrap();
    let next = tokio::time::timeout(WAIT, proc.next_line_or_exit());
    let info = exited(next.await.expect("the exit within WAIT"));
    assert_eq!(info.code, Some(0));
    let deadline = Instant::now() + WAIT;
    while hub_platform::native().is_alive(grandchild) {
        assert!(Instant::now() < deadline, "{grandchild} still runs");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn a_long_line_gets_through_while_the_output_comes_back() {
    let mut proc = StdioProcess::spawn(copies_stdin()).unwrap();
    let long = a_line_the_pipes_cannot_hold();
    let both = async {
        proc.send_line(&long).await.unwrap();
        proc.send_line(&json!({"n": 2})).await.unwrap();
        assert!(line(proc.next_line_or_exit().await) == long);
        assert_eq!(line(proc.next_line_or_exit().await), json!({"n": 2}));
    };
    tokio::time::timeout(WAIT, both).await.expect("within WAIT");
}

#[tokio::test]
async fn a_long_line_is_finished_after_its_send_was_cancelled() {
    let long = a_line_the_pipes_cannot_hold();
    for send_next in [false, true] {
        let mut proc = StdioProcess::spawn(copies_stdin()).unwrap();
        proc.send_line(&json!({"n": 1})).await.unwrap();
        assert_eq!(line(proc.next_line_or_exit().await), json!({"n": 1}));
        tokio::select! {
            biased;
            sent = proc.send_line(&long) => panic!("sent at once: {sent:?}"),
            () = std::future::ready(()) => {}
        }
        let rest = async {
            if send_next {
                proc.send_line(&json!({"n": 2})).await.unwrap();
            }
            assert!(line(proc.next_line_or_exit().await) == long);
            if send_next {
                assert_eq!(line(proc.next_line_or_exit().await), json!({"n": 2}));
            }
        };
        tokio::time::timeout(WAIT, rest).await.expect("within WAIT");
    }
}
