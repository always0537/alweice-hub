//! The runner: finding the link, and how a sign-in ends, against fake CLIs.

use std::path::Path;
use std::time::Duration;

use hub_platform::testing::{CliScript, read_recording, write_failing_cli, write_recording_cli};
use tokio::process::Command;

use super::testing::{Running, WAIT};
use super::{KEEP_BYTES, Kept, LINK_LIMIT, find_link, run};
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
fn a_sentence_is_counted_once_also_past_the_limit() {
    const SENTENCE: &str = "not the full code";
    let mut kept = Kept::default();
    let mut print = |text: &str| {
        kept.bytes.extend_from_slice(text.as_bytes());
        let new = kept.count_new(SENTENCE);
        kept.trim(Some(SENTENCE));
        assert!(kept.bytes.len() <= KEEP_BYTES);
        new
    };
    assert_eq!(print("That is not the fu"), 0);
    assert_eq!(print("ll code.\n"), 1);
    assert_eq!(print("\n"), 0);
    // Pushes the first one out; the second must count all the same.
    assert_eq!(print(&"x".repeat(KEEP_BYTES)), 0);
    assert_eq!(print("not the full code"), 1);
    assert_eq!(print(&"x".repeat(100)), 0);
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
