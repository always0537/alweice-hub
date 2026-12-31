//! On Linux the id of an empty process group can be reused, so nothing is killed after the exit.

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

const SEND_TIMEOUT: Duration = Duration::from_secs(5);
const PIECE: usize = 64 * 1024;
const STDERR_LINES: usize = 20;
const STDERR_GRACE: Duration = Duration::from_millis(500);
const REASON_CHARS: usize = 200;

pub struct StdioProcess {
    child: Child,
    group: ProcessGroup,
    pipes: Pipes,
    stderr_tail: Arc<Mutex<VecDeque<String>>>,
    stderr_task: Option<JoinHandle<()>>,
    exited: Option<Option<i32>>,
    exit_info: Option<ExitInfo>,
}

/// Stdout is read while writing: a process waiting for its output to be read takes no input.
struct Pipes {
    stdin: Option<ChildStdin>,
    unsent: Unsent,
    stdout: BufReader<ChildStdout>,
    line_buf: Vec<u8>,
    stdout_done: bool,
    read_ahead: VecDeque<serde_json::Value>,
}

#[derive(Default)]
struct Unsent {
    bytes: Vec<u8>,
    written: usize,
    give_up_at: Option<Instant>,
}

impl Unsent {
    fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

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

    fn is_read(&self) -> bool {
        self.stdout_done && self.read_ahead.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum LineOrExit {
    Line(serde_json::Value),
    Exited(ExitInfo),
}

enum LineOrCode {
    Line(Option<serde_json::Value>),
    Exit(Option<i32>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExitInfo {
    /// `None` when a signal ended it. Windows has no signals: a killed process has exit code 1.
    pub code: Option<i32>,
    pub stderr_tail: Vec<String>,
}

impl ExitInfo {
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

    pub async fn send_line(&mut self, json: &serde_json::Value) -> Result<(), DriverError> {
        let mut line = json.to_string();
        line.push('\n');
        self.pipes.send(&line).await
    }

    pub async fn next_line(&mut self) -> Option<serde_json::Value> {
        self.pipes.line().await
    }

    /// Waits for both: something the process started can hold stdout open after it exited.
    pub async fn next_line_or_exit(&mut self) -> LineOrExit {
        loop {
            if self.pipes.is_read() {
                return LineOrExit::Exited(self.finish_exit().await);
            }
            let got = if self.exited.is_some() {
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
                LineOrCode::Line(None) => {}
                LineOrCode::Exit(code) => self.exited_with(code),
            }
        }
    }

    pub async fn wait_exit(&mut self) -> ExitInfo {
        self.finish_exit().await
    }

    fn exited_with(&mut self, code: Option<i32>) {
        self.group.kill();
        self.exited = Some(code);
        self.pipes.close_stdin();
    }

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

    pub fn close_stdin(&mut self) {
        self.pipes.close_stdin();
    }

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
            *done = true;
        }
        let line = std::mem::take(line_buf);
        if let Ok(value) = serde_json::from_slice(&line) {
            return Some(value);
        }
    }
}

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

#[cfg(test)]
mod tests;
