use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hub_agent::session::{DriverError, ExitInfo, LineOrExit, StdioProcess};
use hub_platform::testing::{CliScript, write_recording_cli};
use serde_json::json;
use tokio::process::Command;

/// On a slow Windows CI machine PowerShell can take several seconds just to start.
const WAIT: Duration = Duration::from_secs(30);

fn fake_cli(dir: &Path, script: CliScript) -> PathBuf {
    write_recording_cli(dir, "agent", &script).unwrap()
}

fn gone_within(pid: u32, limit: Duration) -> bool {
    let platform = hub_platform::native();
    let deadline = Instant::now() + limit;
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

fn read_pid(file: &Path) -> u32 {
    let deadline = Instant::now() + WAIT;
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

#[cfg(windows)]
fn with_grandchild(own: &Path, grandchild: &Path, exit_at_once: bool) -> Command {
    let script = format!(
        "Set-Content -Encoding ascii -Path '{}' -Value $PID; \
         $p = Start-Process -FilePath ping -ArgumentList '-n','61','127.0.0.1' -NoNewWindow \
         -PassThru; Set-Content -Encoding ascii -Path '{}' -Value $p.Id; {}",
        own.display(),
        grandchild.display(),
        if exit_at_once {
            "exit 0"
        } else {
            "Start-Sleep -Seconds 60"
        }
    );
    let mut cmd = Command::new("powershell");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", &script]);
    cmd
}

#[cfg(unix)]
fn with_grandchild(own: &Path, grandchild: &Path, exit_at_once: bool) -> Command {
    let script = if exit_at_once {
        "echo $$ > \"$1\"; sleep 60 & echo $! > \"$2\"; exit 0"
    } else {
        "echo $$ > \"$1\"; sleep 60 & echo $! > \"$2\"; sleep 60"
    };
    let mut cmd = Command::new("/bin/sh");
    cmd.args(["-c", script, "sh"]).arg(own).arg(grandchild);
    cmd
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

#[tokio::test]
async fn sends_and_reads_json_lines() {
    let dir = tempfile::tempdir().unwrap();
    let cli = fake_cli(
        dir.path(),
        CliScript {
            stdout: vec!["not json".into()],
            replies: vec![("\"ping\"".into(), vec!["{\"pong\":{{id}}}".into()])],
            ..CliScript::default()
        },
    );
    let mut proc = StdioProcess::spawn(Command::new(&cli)).unwrap();
    proc.send_line(&json!({"id": 1, "m": "ping"}))
        .await
        .unwrap();
    assert_eq!(proc.next_line().await, Some(json!({"pong": 1})));
    proc.send_line(&json!({"id": 2, "m": "ping"}))
        .await
        .unwrap();
    assert_eq!(proc.next_line().await, Some(json!({"pong": 2})));
    proc.close_stdin();
    assert_eq!(proc.next_line().await, None);
    assert_eq!(proc.wait_exit().await.reason(), None);
}

#[tokio::test]
async fn exit_reason_uses_the_last_stderr_line() {
    let dir = tempfile::tempdir().unwrap();
    let cli = fake_cli(
        dir.path(),
        CliScript {
            stderr: vec!["first".into(), "second".into(), "".into()],
            exit_code: 2,
            ..CliScript::default()
        },
    );
    let mut proc = StdioProcess::spawn(Command::new(&cli)).unwrap();
    proc.close_stdin();
    assert_eq!(proc.next_line().await, None);
    let exit = proc.wait_exit().await;
    assert_eq!(exit.code, Some(2));
    assert_eq!(exit.reason().as_deref(), Some("exit code 2: second"));

    let ok_dir = tempfile::tempdir().unwrap();
    let ok = fake_cli(
        ok_dir.path(),
        CliScript {
            stderr: vec!["a warning".into()],
            ..CliScript::default()
        },
    );
    let mut proc = StdioProcess::spawn(Command::new(&ok)).unwrap();
    proc.close_stdin();
    assert_eq!(proc.wait_exit().await.reason(), None);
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
async fn dropping_kills_the_whole_group() {
    let dir = tempfile::tempdir().unwrap();
    let own = dir.path().join("own.pid");
    let grandchild = dir.path().join("grandchild.pid");
    let proc = StdioProcess::spawn(with_grandchild(&own, &grandchild, false)).unwrap();
    let own = read_pid(&own);
    let grandchild = read_pid(&grandchild);
    assert!(hub_platform::native().is_alive(grandchild));
    drop(proc);
    assert!(gone_within(own, WAIT), "{own} still runs");
    assert!(
        gone_within(grandchild, WAIT),
        "grandchild {grandchild} still runs"
    );
}

#[tokio::test]
async fn exit_kills_grandchildren_holding_stdout() {
    let dir = tempfile::tempdir().unwrap();
    let own = dir.path().join("own.pid");
    let grandchild_file = dir.path().join("grandchild.pid");
    let mut proc = StdioProcess::spawn(with_grandchild(&own, &grandchild_file, true)).unwrap();
    let exit = tokio::time::timeout(WAIT, proc.wait_exit())
        .await
        .expect("wait_exit within WAIT");
    assert_eq!(exit.code, Some(0));
    let grandchild = read_pid(&grandchild_file);
    assert!(
        gone_within(grandchild, WAIT),
        "grandchild {grandchild} still runs"
    );
    let rest =
        tokio::time::timeout(WAIT, async { while proc.next_line().await.is_some() {} }).await;
    assert!(rest.is_ok(), "stdout did not end");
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
    let dir = tempfile::tempdir().unwrap();
    let own = dir.path().join("own.pid");
    let grandchild_file = dir.path().join("grandchild.pid");
    let mut proc = StdioProcess::spawn(with_grandchild(&own, &grandchild_file, true)).unwrap();
    let info = tokio::time::timeout(WAIT, async {
        loop {
            if let LineOrExit::Exited(info) = proc.next_line_or_exit().await {
                break info;
            }
        }
    })
    .await
    .expect("next_line_or_exit sees the exit within WAIT");
    assert_eq!(info.code, Some(0));
    let grandchild = read_pid(&grandchild_file);
    assert!(
        gone_within(grandchild, WAIT),
        "grandchild {grandchild} still runs"
    );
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

fn long_line() -> serde_json::Value {
    json!({"pictures": "x".repeat(25_000_000)})
}

#[tokio::test]
async fn a_long_line_gets_through_while_the_output_comes_back() {
    let mut proc = StdioProcess::spawn(copies_stdin()).unwrap();
    let long = long_line();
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
    let long = long_line();
    for send_next in [false, true] {
        let mut proc = StdioProcess::spawn(copies_stdin()).unwrap();
        proc.send_line(&json!({"n": 1})).await.unwrap();
        assert_eq!(line(proc.next_line_or_exit().await), json!({"n": 1}));
        let cancelled = tokio::time::timeout(Duration::from_millis(1), proc.send_line(&long)).await;
        assert!(cancelled.is_err(), "sent within a millisecond");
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
