//! `run_once` against real processes: a command, and a grandchild it starts.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hub_platform::run_once;
use tokio::process::Command;

/// Long enough for PowerShell to start on a busy machine.
const LIMIT: Duration = Duration::from_secs(60);
const KEEP: usize = 1000;

/// A command that runs `powershell` on Windows and `sh` on Linux.
#[cfg(windows)]
fn shell(powershell: &str, _sh: &str) -> Command {
    let mut cmd = Command::new("powershell");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", powershell]);
    cmd
}

#[cfg(unix)]
fn shell(_powershell: &str, sh: &str) -> Command {
    let mut cmd = Command::new("/bin/sh");
    cmd.args(["-c", sh]);
    cmd
}

/// Prints `ready`, starts a grandchild that sleeps 60 seconds, writes its own pid and the
/// grandchild's to `pids`, then sleeps 60 seconds.
fn sleeper(pids: &Path) -> Command {
    let file = pids.display();
    shell(
        &format!(
            "Write-Output ready; \
             $p = Start-Process -FilePath ping -ArgumentList '-n','61','127.0.0.1' \
             -NoNewWindow -PassThru; \
             Set-Content -Encoding ascii -Path '{file}' -Value \"$PID $($p.Id) end\"; \
             Start-Sleep -Seconds 60"
        ),
        &format!("echo ready; sleep 60 & echo \"$$ $! end\" > '{file}'; sleep 60"),
    )
}

/// The pids `sleeper` wrote, waiting up to 60 seconds for them.
fn read_pids(file: &Path) -> Vec<u32> {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        if let Ok(text) = std::fs::read_to_string(file)
            && let Some(pids) = text.trim().strip_suffix(" end")
        {
            return pids.split(' ').map(|pid| pid.parse().unwrap()).collect();
        }
        assert!(Instant::now() < deadline, "no pids in {}", file.display());
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn assert_gone(pids: &[u32]) {
    let platform = hub_platform::native();
    let deadline = Instant::now() + Duration::from_secs(5);
    while pids.iter().any(|&pid| platform.is_alive(pid)) {
        assert!(Instant::now() < deadline, "one of {pids:?} still runs");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn text(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).unwrap().trim()
}

#[tokio::test]
async fn keeps_output_and_the_exit_code() {
    let cmd = shell(
        "[Console]::Out.WriteLine('to stdout'); [Console]::Error.WriteLine('to stderr'); exit 3",
        "echo 'to stdout'; echo 'to stderr' >&2; exit 3",
    );
    let run = run_once(cmd, LIMIT, KEEP).await.unwrap();
    assert_eq!(text(&run.stdout), "to stdout");
    assert_eq!(text(&run.stderr), "to stderr");
    assert_eq!(run.code, Some(3));
    assert!(!run.timed_out);
}

#[tokio::test]
async fn keeps_only_the_start_of_long_output() {
    // More than any pipe holds, so it only ends when the rest is read too.
    let cmd = shell(
        "$rest = 'x' * 600000; [Console]::Out.Write('out' + $rest); \
         [Console]::Error.Write('err' + $rest)",
        "rest() { head -c 600000 /dev/zero | tr '\\0' x; }; \
         printf out; rest; printf err >&2; rest >&2",
    );
    let run = run_once(cmd, LIMIT, KEEP).await.unwrap();
    let kept = |start: &str| format!("{start}{}", "x".repeat(KEEP - start.len()));
    assert_eq!(text(&run.stdout), kept("out"));
    assert_eq!(text(&run.stderr), kept("err"));
    assert_eq!(run.code, Some(0));
    assert!(!run.timed_out);
}

#[tokio::test]
async fn a_timeout_ends_the_whole_group() {
    let dir = tempfile::tempdir().unwrap();
    let file: PathBuf = dir.path().join("pids");
    let cmd = sleeper(&file);
    // The clock the limit runs on stands still until the grandchild has started: while a
    // blocking task runs, Tokio does not move a paused clock on its own.
    tokio::time::pause();
    let waiting = tokio::task::spawn_blocking(move || read_pids(&file));
    let (run, pids) = tokio::join!(run_once(cmd, Duration::from_secs(2), KEEP), async {
        let pids = waiting.await.unwrap();
        tokio::time::resume();
        pids
    });
    let run = run.unwrap();
    assert!(run.timed_out);
    assert_eq!(run.code, None);
    // The grandchild prints to the same pipe.
    assert!(run.stdout.starts_with(b"ready"), "{:?}", run.stdout);
    assert_eq!(pids.len(), 2);
    assert_gone(&pids);
}

#[tokio::test]
async fn dropping_it_ends_the_whole_group() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("pids");
    let run = run_once(sleeper(&file), LIMIT, KEEP);
    let waiting = tokio::task::spawn_blocking(move || read_pids(&file));
    let pids = tokio::select! {
        run = run => panic!("ended on its own: {run:?}"),
        pids = waiting => pids.unwrap(),
    };
    assert_eq!(pids.len(), 2);
    assert_gone(&pids);
}

#[tokio::test]
async fn a_missing_program_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let cmd = Command::new(dir.path().join("no-such-program"));
    let err = run_once(cmd, LIMIT, KEEP).await.unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::NotFound, "{err}");
}

#[tokio::test]
async fn stdin_is_empty() {
    let cmd = shell(
        "Write-Output \"read:$([Console]::In.ReadToEnd().Length)\"",
        "echo \"read:$(cat | wc -c | tr -d ' ')\"",
    );
    let run = run_once(cmd, LIMIT, KEEP).await.unwrap();
    assert_eq!(text(&run.stdout), "read:0");
    assert!(!run.timed_out);
}
