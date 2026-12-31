use std::path::Path;
use std::time::{Duration, Instant};

use hub_agent::session::StdioProcess;
use tokio::process::Command;

/// On a slow Windows CI machine PowerShell can take several seconds just to start.
const WAIT: Duration = Duration::from_secs(30);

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
