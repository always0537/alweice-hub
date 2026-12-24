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
//!
//! A short-lived process is read with [`StdioProcess::next_line`] until stdout ends, then
//! [`StdioProcess::wait_exit`]. A long-lived one (a live session) is read with
//! [`StdioProcess::next_line_or_exit`], which waits for both at once (K111): a process whose
//! child still holds stdout is seen to exit all the same.

use std::collections::VecDeque;
use std::io;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hub_platform::ProcessGroup;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::task::JoinHandle;
use tokio::time::{Instant, timeout_at};

use super::DriverError;

/// How long the process may go without taking in any more of a line. Not a limit on the whole
/// line: one with pictures in it is tens of MB.
const SEND_TIMEOUT: Duration = Duration::from_secs(5);
/// How much of a line is written at a time.
const PIECE: usize = 64 * 1024;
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
    pipes: Pipes,
    stderr_tail: Arc<Mutex<VecDeque<String>>>,
    stderr_task: Option<JoinHandle<()>>,
    /// The exit code once the process has exited (`Some(None)`: ended by a signal, Linux).
    exited: Option<Option<i32>>,
    /// How it ended, once that is fully known (stderr read): returned again by every later
    /// [`StdioProcess::wait_exit`] and [`StdioProcess::next_line_or_exit`].
    exit_info: Option<ExitInfo>,
}

/// The stdin and stdout of a process. While a line is written, stdout is read too: a process that
/// waits for its output to be read takes in no input, and a long line would never get through.
struct Pipes {
    stdin: Option<ChildStdin>,
    /// What is still to be written. Kept here, so a write that is cancelled is finished by the
    /// next call, whichever it is, and never leaves half a line.
    unsent: Unsent,
    stdout: BufReader<ChildStdout>,
    /// The line being read: kept here, not in the reading future, so a read that is cancelled
    /// loses nothing and the next one goes on from where it stopped.
    line_buf: Vec<u8>,
    stdout_done: bool,
    /// The lines read while writing, oldest first.
    read_ahead: VecDeque<serde_json::Value>,
}

/// See [`Pipes::unsent`].
#[derive(Default)]
struct Unsent {
    bytes: Vec<u8>,
    /// How many of `bytes` are written.
    written: usize,
    /// When the process has taken in nothing for too long.
    give_up_at: Option<Instant>,
}

impl Unsent {
    fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    /// Writes all of it and flushes. Cancel-safe.
    async fn write_to(&mut self, stdin: &mut ChildStdin) -> io::Result<()> {
        loop {
            let give_up_at = *self
                .give_up_at
                .get_or_insert_with(|| Instant::now() + SEND_TIMEOUT);
            let rest = &self.bytes[self.written..];
            if rest.is_empty() {
                timeout_at(give_up_at, stdin.flush()).await??;
                *self = Unsent::default();
                return Ok(());
            }
            let piece = &rest[..rest.len().min(PIECE)];
            let written = timeout_at(give_up_at, stdin.write(piece)).await??;
            if written == 0 {
                return Err(io::ErrorKind::WriteZero.into());
            }
            self.written += written;
            self.give_up_at = None;
        }
    }
}

impl Pipes {
    fn close_stdin(&mut self) {
        self.stdin = None;
        self.unsent = Unsent::default();
    }

    /// Writes `line`, after what is left of the one before it.
    async fn send(&mut self, line: &str) -> Result<(), DriverError> {
        let Some(stdin) = self.stdin.as_mut() else {
            return Err(DriverError::Exited);
        };
        self.unsent.bytes.extend_from_slice(line.as_bytes());
        loop {
            tokio::select! {
                biased;
                written = self.unsent.write_to(stdin) => {
                    if written.is_err() {
                        // What was written of the line is unknown: nothing more goes through
                        // this pipe.
                        self.close_stdin();
                        return Err(DriverError::Exited);
                    }
                    return Ok(());
                }
                read = read_json_line(&mut self.stdout, &mut self.line_buf, &mut self.stdout_done),
                    if !self.stdout_done => self.read_ahead.extend(read),
            }
        }
    }

    /// The next line of stdout that is JSON; `None` at its end. Cancel-safe.
    async fn line(&mut self) -> Option<serde_json::Value> {
        loop {
            if let Some(line) = self.read_ahead.pop_front() {
                return Some(line);
            }
            let read = read_json_line(&mut self.stdout, &mut self.line_buf, &mut self.stdout_done);
            let Some(stdin) = self.stdin.as_mut().filter(|_| !self.unsent.is_empty()) else {
                return read.await;
            };
            tokio::select! {
                read = read => return read,
                written = self.unsent.write_to(stdin) => {
                    if written.is_err() {
                        self.close_stdin();
                    }
                }
            }
        }
    }

    /// Whether every line of stdout was handed out.
    fn is_read(&self) -> bool {
        self.stdout_done && self.read_ahead.is_empty()
    }
}

/// What [`StdioProcess::next_line_or_exit`] got.
#[derive(Debug, Clone, PartialEq)]
pub enum LineOrExit {
    /// A line of stdout that is JSON.
    Line(serde_json::Value),
    /// The process has exited, and every line it printed was handed out before.
    Exited(ExitInfo),
}

/// What the race in [`StdioProcess::next_line_or_exit`] ended with.
enum LineOrCode {
    Line(Option<serde_json::Value>),
    Exit(Option<i32>),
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
            pipes: Pipes {
                stdin: Some(stdin),
                unsent: Unsent::default(),
                stdout: BufReader::new(stdout),
                line_buf: Vec::new(),
                stdout_done: false,
                read_ahead: VecDeque::new(),
            },
            stderr_tail,
            stderr_task: Some(stderr_task),
            exited: None,
            exit_info: None,
        })
    }

    /// Writes `json` on one line and flushes it. `Err(DriverError::Exited)` when that fails or
    /// the process takes in nothing for 5 seconds (it has exited, or stops reading), and after
    /// [`close_stdin`](Self::close_stdin) or [`wait_exit`](Self::wait_exit). When the future is
    /// dropped part way, the rest of the line goes out with the next call that reads or writes.
    pub async fn send_line(&mut self, json: &serde_json::Value) -> Result<(), DriverError> {
        let mut line = json.to_string();
        line.push('\n');
        self.pipes.send(&line).await
    }

    /// The next line of stdout that is JSON; other lines are skipped. `None` at the end of
    /// stdout. Cancel-safe: when the future is dropped part way, the part of the line read so
    /// far is kept for the next call.
    pub async fn next_line(&mut self) -> Option<serde_json::Value> {
        self.pipes.line().await
    }

    /// The next line of stdout that is JSON (other lines are skipped), or how the process
    /// ended once it has exited and every line it printed was handed out. Waits for both at
    /// once, so the exit is seen also while something the process started still holds stdout
    /// open: the group is killed as soon as the process exits, which closes the pipe. After
    /// `Exited`, every call returns the same `Exited`. Cancel-safe: the part of a line read so
    /// far stays in the process, and waiting for the exit loses nothing.
    pub async fn next_line_or_exit(&mut self) -> LineOrExit {
        loop {
            if self.pipes.is_read() {
                return LineOrExit::Exited(self.finish_exit().await);
            }
            let got = if self.exited.is_some() {
                // The group is killed: what is left in the pipe comes, then its end.
                LineOrCode::Line(self.next_line().await)
            } else {
                let read = self.pipes.line();
                let wait = self.child.wait();
                tokio::select! {
                    line = read => LineOrCode::Line(line),
                    status = wait => LineOrCode::Exit(status.ok().and_then(|s| s.code())),
                }
            };
            match got {
                LineOrCode::Line(Some(line)) => return LineOrExit::Line(line),
                // stdout ended: the loop waits for the exit.
                LineOrCode::Line(None) => {}
                LineOrCode::Exit(code) => self.exited_with(code),
            }
        }
    }

    /// Waits for the process to exit, kills its group at once (so whatever it started ends
    /// too, also when that still holds stdout or stderr), and returns how it ended.
    pub async fn wait_exit(&mut self) -> ExitInfo {
        self.finish_exit().await
    }

    /// Records that the process exited with `code`, and kills its group at once (K8).
    fn exited_with(&mut self, code: Option<i32>) {
        self.group.kill();
        self.exited = Some(code);
        self.pipes.close_stdin();
    }

    /// How the process ended: waits for its exit when not known yet, then for the rest of its
    /// stderr (up to `STDERR_GRACE`). Cancel-safe; the result is kept and returned again.
    async fn finish_exit(&mut self) -> ExitInfo {
        if let Some(info) = &self.exit_info {
            return info.clone();
        }
        let code = match self.exited {
            Some(code) => code,
            None => {
                let code = self.child.wait().await.ok().and_then(|s| s.code());
                self.exited_with(code);
                code
            }
        };
        if let Some(task) = self.stderr_task.as_mut() {
            if tokio::time::timeout(STDERR_GRACE, &mut *task)
                .await
                .is_err()
            {
                task.abort();
            }
            self.stderr_task = None;
        }
        let stderr_tail = self.stderr_tail.lock().map_or_else(
            |poisoned| poisoned.into_inner().iter().cloned().collect(),
            |tail| tail.iter().cloned().collect(),
        );
        let info = ExitInfo { code, stderr_tail };
        self.exit_info = Some(info.clone());
        info
    }

    /// Closes stdin; [`send_line`](Self::send_line) then fails with `Exited`.
    pub fn close_stdin(&mut self) {
        self.pipes.close_stdin();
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

/// The next line of `stdout` that is JSON; other lines are skipped. `None` once stdout has
/// ended (`done` is then set). The part of a line read so far is kept in `line_buf`, so a
/// future dropped part way loses nothing.
async fn read_json_line(
    stdout: &mut BufReader<ChildStdout>,
    line_buf: &mut Vec<u8>,
    done: &mut bool,
) -> Option<serde_json::Value> {
    loop {
        if *done {
            return None;
        }
        let read = stdout.read_until(b'\n', line_buf).await;
        if !matches!(read, Ok(n) if n > 0) {
            *done = true;
        }
        if line_buf.is_empty() {
            continue;
        }
        if !line_buf.ends_with(b"\n") && !*done {
            // The last line has no line end: stdout ended with it.
            *done = true;
        }
        let line = std::mem::take(line_buf);
        if let Ok(value) = serde_json::from_slice(&line) {
            return Some(value);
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
