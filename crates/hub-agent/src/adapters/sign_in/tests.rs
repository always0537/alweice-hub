//! The runner: finding the link, and how a sign-in ends, against fake CLIs.

use std::path::Path;
use std::time::Duration;

use hub_platform::testing::{CliScript, read_recording, write_failing_cli, write_recording_cli};
use tokio::process::Command;

use super::testing::{Running, WAIT};
use super::{LINK_LIMIT, REFUSAL_LIMIT, find_link, has_text_line, run};
use crate::adapters::testing::assert_gone;
use crate::sign_in::{SignInError, SignInStep};

const CLAUDE_URL: &str = "https://claude.ai/oauth/authorize?code=true&client_id=x&state=y";
const AGY_URL: &str = "https://accounts.google.com/o/oauth2/auth?client_id=x&state=y";

/// What `claude auth login` 2.1.356 prints to stdout.
fn claude_output() -> String {
    format!(
        "Opening browser to sign in…\nIf the browser didn't open, visit:\n{CLAUDE_URL}\n\
         Paste code here if prompted > "
    )
}

/// The same in an environment that supports links in the terminal (OSC 8).
fn claude_output_linked() -> String {
    format!(
        "Opening browser to sign in…\nIf the browser didn't open, visit:\n\
         \u{1b}]8;;{CLAUDE_URL}\u{7}{CLAUDE_URL}\u{1b}]8;;\u{7}\nPaste code here if prompted > "
    )
}

/// What `agy login --no-browser` 1.6.3 prints.
fn agy_output() -> String {
    format!(
        "Open this URL in a browser to sign in with Google:\n\n  {AGY_URL}\n\n\
         Paste the authorization code (or full callback URL) and press Enter:\n"
    )
}

#[test]
fn the_link_is_found() {
    let coloured = format!("Visit \u{1b}[4;34m{CLAUDE_URL}\u{1b}[0m\r\n");
    for (output, url) in [
        (claude_output(), CLAUDE_URL),
        (claude_output_linked(), CLAUDE_URL),
        (agy_output(), AGY_URL),
        (coloured, CLAUDE_URL),
    ] {
        let bytes = output.as_bytes();
        assert_eq!(find_link(bytes).as_deref(), Some(url), "{output:?}");
        // However it is cut, a prefix gives the whole link or none, and once there it stays.
        let mut found = false;
        for end in 0..=bytes.len() {
            match find_link(&bytes[..end]) {
                Some(link) => {
                    assert_eq!(link, url, "{:?}", &output.as_bytes()[..end]);
                    found = true;
                }
                None => assert!(!found, "lost after {end} bytes of {output:?}"),
            }
        }
    }

    for output in [
        CLAUDE_URL.to_string(),
        format!("visit: {CLAUDE_URL}"),
        "http://example.com/a \n".to_string(),
        "http://example.com/?next=https://example.com/a \n".to_string(),
        "javascript:alert(1) \n".to_string(),
        "https:// \n".to_string(),
    ] {
        assert_eq!(find_link(output.as_bytes()), None, "{output:?}");
    }
}

#[test]
fn a_line_counts_once_it_is_finished() {
    for (output, expected) in [
        ("", false),
        ("That's not", false),
        ("\n \r\n", false),
        ("\n\u{1b}[31m\u{1b}[0m\n", false),
        ("\nThat's not", false),
        ("That's not it.\n", true),
        ("\n\u{1b}[31mThat's not it.\u{1b}[0m\r\nPaste", true),
    ] {
        assert_eq!(has_text_line(output.as_bytes()), expected, "{output:?}");
    }
}

fn start(cli: &Path, limit: Duration) -> Running {
    let cmd = Command::new(cli);
    Running::start(move |io| run(cmd, None, io, limit))
}

#[tokio::test]
async fn ending_without_a_code() {
    for (exit_code, expected) in [(0, Ok(())), (3, Err(SignInError::Ended { code: Some(3) }))] {
        let dir = tempfile::tempdir().unwrap();
        let cli = write_failing_cli(dir.path(), "agent", "bye", exit_code).unwrap();
        let (result, steps) = start(&cli, WAIT).end().await;
        assert_eq!(result, expected);
        assert_eq!(steps, []);
    }
}

#[tokio::test]
async fn no_link_in_time() {
    assert_eq!(LINK_LIMIT, Duration::from_secs(60));

    let dir = tempfile::tempdir().unwrap();
    let script = CliScript {
        stdout: vec!["Visit http://example.com/a now".into()],
        ..CliScript::default()
    };
    let cli = write_recording_cli(dir.path(), "agent", &script).unwrap();
    // Long enough for the fake to have started, so there is a process to see ended.
    let (result, steps) = start(&cli, Duration::from_secs(10)).end().await;
    assert_eq!(result, Err(SignInError::NoLink));
    assert_eq!(steps, []);
    assert_gone(&[read_recording(&cli).unwrap().pid]).await;
}

#[tokio::test]
async fn a_link_on_stderr_and_nobody_sending_codes() {
    let dir = tempfile::tempdir().unwrap();
    let script = CliScript {
        stderr: vec![format!("Visit {AGY_URL}")],
        ..CliScript::default()
    };
    let cli = write_recording_cli(dir.path(), "agent", &script).unwrap();
    let mut running = start(&cli, WAIT);
    let url = AGY_URL.to_string();
    assert_eq!(running.step().await, SignInStep::PasteCode { url });

    running.codes = tokio::sync::mpsc::unbounded_channel().0;
    // Nothing marks that the runner saw the sender go and went on, so it gets a moment in which
    // it could wrongly end the CLI.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let pid = read_recording(&cli).unwrap().pid;
    assert!(super::testing::is_alive(pid));
    running.cancel().await;
    assert_gone(&[pid]).await;
}

/// Prints a line and then the link to stderr, so that the link's step says both were read.
fn talks_on_stderr() -> CliScript {
    CliScript {
        stderr: vec!["A warning.".into(), format!("Visit {CLAUDE_URL}")],
        err_replies: vec![("bad".into(), vec!["Not accepted.".into()])],
        exits: vec![("bad".into(), 1), ("good".into(), 0)],
        ..CliScript::default()
    }
}

#[tokio::test]
async fn a_line_before_the_code_is_not_reported() {
    let dir = tempfile::tempdir().unwrap();
    let cli = write_recording_cli(dir.path(), "agent", &talks_on_stderr()).unwrap();
    let limit = Duration::from_millis(100);
    let cmd = Command::new(&cli);
    let mut running = Running::start(move |io| run(cmd, Some(limit), io, WAIT));
    let url = CLAUDE_URL.to_string();
    assert_eq!(running.step().await, SignInStep::PasteCode { url });

    running.send("unanswered");
    // Only time can show that no report comes: well past the limit after which one would.
    tokio::time::sleep(limit * 10).await;
    running.send("good");
    assert_eq!(running.end().await, (Ok(()), vec![]));
}

#[tokio::test]
async fn ending_right_after_the_line_is_a_refusal() {
    assert_eq!(REFUSAL_LIMIT, Duration::from_secs(1));

    let dir = tempfile::tempdir().unwrap();
    let cli = write_recording_cli(dir.path(), "agent", &talks_on_stderr()).unwrap();
    let cmd = Command::new(&cli);
    // A long limit, so that a fake slow to end on a busy machine still ends within it.
    let mut running = Running::start(move |io| run(cmd, Some(WAIT), io, WAIT));
    running.step().await;
    running.send("bad");
    assert_eq!(
        running.end().await,
        (Err(SignInError::CodeRejected), vec![])
    );
}

/// A process that starts a child sleeping 60 seconds on the same stdout, writes that child's
/// pid to `pid_file` and exits with 0.
#[cfg(windows)]
fn leaves_a_child(pid_file: &Path) -> Command {
    let script = format!(
        "$p = Start-Process -FilePath ping -ArgumentList '-n','61','127.0.0.1' -NoNewWindow \
         -PassThru; Set-Content -Encoding ascii -Path '{}' -Value $p.Id; exit 0",
        pid_file.display()
    );
    let mut cmd = Command::new("powershell");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", &script]);
    cmd
}

#[cfg(unix)]
fn leaves_a_child(pid_file: &Path) -> Command {
    let mut cmd = Command::new("/bin/sh");
    cmd.args(["-c", "sleep 60 & echo $! > \"$1\"; exit 0", "sh"])
        .arg(pid_file);
    cmd
}

#[tokio::test]
async fn a_child_left_behind_does_not_hold_the_result() {
    let dir = tempfile::tempdir().unwrap();
    let pid_file = dir.path().join("child.pid");
    let cmd = leaves_a_child(&pid_file);
    // `end` waits half as long as the child sleeps.
    let (result, _) = Running::start(move |io| run(cmd, None, io, WAIT))
        .end()
        .await;
    assert_eq!(result, Ok(()));
    let pid = std::fs::read_to_string(&pid_file).unwrap();
    assert_gone(&[pid.trim().parse().unwrap()]).await;
}
