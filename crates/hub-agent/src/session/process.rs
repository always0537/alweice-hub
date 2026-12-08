//! An agent CLI run as a process that talks one JSON value per line on stdin and stdout.
//!
//! It runs in a process group of its own ([`hub_platform::spawn_grouped`]); the group is killed
//! as soon as the process is seen to have exited, by [`StdioProcess::kill`], and on drop, so
//! nothing it started outlives it.
//!
//! Order on Linux (K8): tokio's `wait` reaps the process before this code learns it exited, so
//! the group is killed right after the reaping, not before. While anything is left in the
//! group its id (the leader's pid) is not given to a new process, so that kill reaches only
//! the group. When the group is already empty, its id could in principle have been reused by
//! then and the kill reach another group; that window is the moment between the reaping and
//! the kill, and is accepted. Once the exit is recorded, `kill` and drop send nothing.

use std::collections::VecDeque;
use std::io;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hub_platform::ProcessGroup;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::task::JoinHandle;

use super::DriverError;

/// How long writing one line may take.
const SEND_TIMEOUT: Duration = Duration::from_secs(5);
/// How many of the last stderr lines are kept.
const STDERR_LINES: usize = 20;
/// How long, after the process exited, the rest of its stderr is waited for.
const STDERR_GRACE: Duration = Duration::from_millis(500);
/// How many characters of a stderr line a reason keeps.
const REASON_CHARS: usize = 200;

/// A running agent CLI. See the module documentation.
pub struct StdioProcess {
    child: Child,
    group: ProcessGroup,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    /// The line being read: kept here, not in the reading future, so a read that is cancelled
    /// loses nothing and the next one goes on from where it stopped.
    line_buf: Vec<u8>,
    stdout_done: bool,
    stderr_tail: Arc<Mutex<VecDeque<String>>>,
    stderr_task: Option<JoinHandle<()>>,
    /// The exit code once the process has exited (`Some(None)`: ended by a signal, Linux).
    exited: Option<Option<i32>>,
}

/// How a process ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExitInfo {
    /// `None` when it was ended by a signal (or its status could not be read). Windows has no
    /// signals: a process ended by [`StdioProcess::kill`] there has exit code 1.
    pub code: Option<i32>,
    /// The last lines of its stderr, oldest first, without their `\n`.
    pub stderr_tail: Vec<String>,
}

impl ExitInfo {
    /// Why the process ended, for people: `exit code N` or `terminated`, followed by `: ` and
    /// the last stderr line that is not blank (trimmed, at most 200 characters) when there is
    /// one. `None` when it exited with 0.
    pub fn reason(&self) -> Option<String> {
        let head = match self.code {
            Some(0) => return None,
            Some(code) => format!("exit code {code}"),
            None => "terminated".to_string(),
        };
        let last = self
            .stderr_tail
            .iter()
            .rev()
            .map(|line| line.trim())
            .find(|line| !line.is_empty());
        Some(match last {
            Some(line) => format!(
                "{head}: {}",
                line.chars().take(REASON_CHARS).collect::<String>()
            ),
            None => head,
        })
    }
}

impl StdioProcess {
    /// Starts `cmd` with stdin, stdout and stderr piped, in a process group of its own. Must be
    /// called within a Tokio runtime (stderr is read by a task).
    pub fn spawn(mut cmd: Command) -> io::Result<StdioProcess> {
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let (mut child, group) = hub_platform::spawn_grouped(cmd)?;
        let pipes = (child.stdin.take(), child.stdout.take(), child.stderr.take());
        let (Some(stdin), Some(stdout), Some(stderr)) = pipes else {
            group.kill();
            return Err(io::Error::other("the child's pipes are missing"));
        };
        let stderr_tail = Arc::new(Mutex::new(VecDeque::new()));
        let stderr_task = tokio::spawn(keep_tail(stderr, Arc::clone(&stderr_tail)));
        Ok(StdioProcess {
            child,
            group,
            stdin: Some(stdin),
            stdout: BufReader::new(stdout),
            line_buf: Vec::new(),
            stdout_done: false,
            stderr_tail,
            stderr_task: Some(stderr_task),
            exited: None,
        })
    }

    /// Writes `json` on one line and flushes it. `Err(DriverError::Exited)` when that fails or
    /// takes more than 5 seconds (the process has exited, or stops reading), and after
    /// [`close_stdin`](Self::close_stdin) or [`wait_exit`](Self::wait_exit).
    pub async fn send_line(&mut self, json: &serde_json::Value) -> Result<(), DriverError> {
        let Some(stdin) = self.stdin.as_mut() else {
            return Err(DriverError::Exited);
        };
        let mut line = json.to_string();
        line.push('\n');
        let write = async {
            stdin.write_all(line.as_bytes()).await?;
            stdin.flush().await
        };
        match tokio::time::timeout(SEND_TIMEOUT, write).await {
            Ok(Ok(())) => Ok(()),
            _ => {
                // What was written of the line is unknown: nothing more goes through this pipe.
                self.stdin = None;
                Err(DriverError::Exited)
            }
        }
    }

    /// The next line of stdout that is JSON; other lines are skipped. `None` at the end of
    /// stdout. Cancel-safe: when the future is dropped part way, the part of the line read so
    /// far is kept for the next call.
    pub async fn next_line(&mut self) -> Option<serde_json::Value> {
        loop {
            if self.stdout_done {
                return None;
            }
            let read = self.stdout.read_until(b'\n', &mut self.line_buf).await;
            if !matches!(read, Ok(n) if n > 0) {
                self.stdout_done = true;
            }
            if self.line_buf.is_empty() {
                continue;
            }
            if !self.line_buf.ends_with(b"\n") && !self.stdout_done {
                // The last line has no line end: stdout ended with it.
                self.stdout_done = true;
            }
            let line = std::mem::take(&mut self.line_buf);
            if let Ok(value) = serde_json::from_slice(&line) {
                return Some(value);
            }
        }
    }

    /// Waits for the process to exit, kills its group at once (so whatever it started ends
    /// too, also when that still holds stdout or stderr), and returns how it ended.
    pub async fn wait_exit(&mut self) -> ExitInfo {
        let code = match self.exited {
            Some(code) => code,
            None => {
                let code = self.child.wait().await.ok().and_then(|s| s.code());
                self.group.kill();
                self.exited = Some(code);
                self.stdin = None;
                code
            }
        };
        if let Some(mut task) = self.stderr_task.take()
            && tokio::time::timeout(STDERR_GRACE, &mut task).await.is_err()
        {
            task.abort();
        }
        let stderr_tail = self.stderr_tail.lock().map_or_else(
            |poisoned| poisoned.into_inner().iter().cloned().collect(),
            |tail| tail.iter().cloned().collect(),
        );
        ExitInfo { code, stderr_tail }
    }

    /// Closes stdin; [`send_line`](Self::send_line) then fails with `Exited`.
    pub fn close_stdin(&mut self) {
        self.stdin = None;
    }

    /// Kills the process and everything it started. Nothing once it is known to have exited.
    pub fn kill(&mut self) {
        if self.exited.is_none() {
            self.group.kill();
        }
    }
}

impl Drop for StdioProcess {
    fn drop(&mut self) {
        self.kill();
        if let Some(task) = self.stderr_task.take() {
            task.abort();
        }
    }
}

/// Reads `stderr` to its end, keeping its last lines in `tail`.
async fn keep_tail(stderr: impl AsyncRead + Unpin, tail: Arc<Mutex<VecDeque<String>>>) {
    let mut reader = BufReader::new(stderr);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf).await {
            Ok(n) if n > 0 => {}
            _ => return,
        }
        let line = buf.strip_suffix(b"\n").unwrap_or(&buf);
        let line = String::from_utf8_lossy(line).into_owned();
        let Ok(mut tail) = tail.lock() else { return };
        if tail.len() == STDERR_LINES {
            tail.pop_front();
        }
        tail.push_back(line);
    }
}
