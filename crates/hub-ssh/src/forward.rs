//! A local port forwarded to a port on the remote machine: one long-running `ssh -L` whose remote
//! command waits for its stdin to close.

use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::process::{ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hub_platform::ProcessGroup;
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::process::{Child, ChildStdin};
use tokio::task::JoinHandle;

use crate::run::{OUTPUT_LIMIT, read_tail, spawn_error, text};
use crate::{SshError, classify};

#[cfg(test)]
mod tests;

/// How long one try may take until the local port answers; a login not done by then is
/// [`SshError::Timeout`].
pub(crate) const SETUP_TIMEOUT: Duration = Duration::from_secs(15);
/// How many local ports are tried.
pub(crate) const TRIES: usize = 3;
const POLL: Duration = Duration::from_millis(200);
/// How long `close` lets ssh end by itself once its stdin is closed.
const CLOSE_GRACE: Duration = Duration::from_secs(2);

/// The debug line ssh prints once it has set up its `-L` (or said why it could not): the bind
/// result comes before it, so the port check can tell ssh's listener from another program's.
const SESSION_STARTED: &str = "Entering interactive session";

/// A free port on `127.0.0.1` right now (it is let go at once; ssh binds it next).
pub(crate) fn free_port() -> Result<u16, SshError> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .map_err(|e| SshError::Io(format!("cannot find a free local port: {e}")))?;
    listener
        .local_addr()
        .map(|a| a.port())
        .map_err(|e| SshError::Io(format!("cannot find a free local port: {e}")))
}

/// What ssh wrote to stderr, without its debug lines and without the per-connection `channel N:`
/// notes (a connection the remote refused while its hub was starting is not the tunnel's
/// error); the `-L` warnings apart (a `LocalForward` of the user's config that could not be
/// opened says `Permission denied` on Windows, which must not read as a refused login); and
/// whether the session has started.
#[derive(Default)]
pub(crate) struct Stderr {
    pub text: Mutex<String>,
    pub forwards: Mutex<String>,
    pub started: AtomicBool,
}

impl Stderr {
    fn add_line(&self, line: &str) {
        if line.starts_with("debug") {
            if line.contains(SESSION_STARTED) {
                self.started.store(true, Ordering::SeqCst);
            }
            return;
        }
        if line.starts_with("channel ") {
            return;
        }
        let forward_warning = line.starts_with("bind [")
            || line.starts_with("channel_setup_fwd_listener")
            || line.starts_with("Could not request local forwarding");
        let mut text = if forward_warning {
            self.forwards.lock().expect("forward warnings")
        } else {
            self.text.lock().expect("stderr text")
        };
        text.push_str(line);
        text.push('\n');
        if text.len() > 2 * OUTPUT_LIMIT {
            *text = classify::tail(&text, OUTPUT_LIMIT);
        }
    }

    pub(crate) fn snapshot(&self) -> String {
        self.text.lock().expect("stderr text").clone()
    }

    pub(crate) fn forward_warnings(&self) -> String {
        self.forwards.lock().expect("forward warnings").clone()
    }
}

async fn read_stderr<R: AsyncRead + Unpin>(reader: R, into: Arc<Stderr>) {
    let mut reader = BufReader::new(reader);
    let mut line = Vec::new();
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line).await {
            Ok(0) | Err(_) => break,
            Ok(_) => into.add_line(String::from_utf8_lossy(&line).trim_end()),
        }
    }
}

/// An open forward: `127.0.0.1:<local_port>` here goes to the remote port. It stays open until
/// [`Tunnel::close`], until it is dropped, or until the connection or the remote command ends
/// ([`Tunnel::closed`]); each of these also closes the remote command's stdin, so the remote
/// waits no longer.
pub struct Tunnel {
    pub local_port: u16,
    child: Child,
    group: ProcessGroup,
    /// Never written; closing it ends the remote command (it reads to the end of its stdin).
    stdin: Option<ChildStdin>,
    stdout: Option<JoinHandle<Vec<u8>>>,
    stderr: Arc<Stderr>,
    stderr_task: Option<JoinHandle<()>>,
    /// The child was waited for: its process group may belong to someone else by now.
    ended: bool,
}

/// One try: ssh started with its pipes read.
pub(crate) struct Started {
    child: Child,
    group: ProcessGroup,
    stdin: Option<ChildStdin>,
    stdout: Option<JoinHandle<Vec<u8>>>,
    stderr: Arc<Stderr>,
    stderr_task: Option<JoinHandle<()>>,
}

/// How a try ended.
pub(crate) enum Setup {
    Open(Box<Tunnel>),
    /// The local port could not be used; try another.
    PortProblem,
    Failed(SshError),
}

impl Started {
    /// Starts `cmd` (stdin, stdout and stderr piped) in a process group tied to this process.
    /// Must run on a thread that lives as long as the tunnel (see `spawn_grouped_tied`).
    pub(crate) fn spawn(mut cmd: tokio::process::Command) -> Result<Started, SshError> {
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let (mut child, group) = hub_platform::spawn_grouped_tied(cmd).map_err(spawn_error)?;
        let stdout = child.stdout.take().expect("stdout is piped");
        let stderr_pipe = child.stderr.take().expect("stderr is piped");
        let stderr = Arc::new(Stderr::default());
        Ok(Started {
            stdin: child.stdin.take(),
            stdout: Some(tokio::spawn(read_tail(stdout, OUTPUT_LIMIT))),
            stderr_task: Some(tokio::spawn(read_stderr(stderr_pipe, Arc::clone(&stderr)))),
            stderr,
            child,
            group,
        })
    }

    /// Waits until ssh listens on `local_port` (at most [`SETUP_TIMEOUT`]).
    pub(crate) async fn wait_open(mut self, local_port: u16) -> Setup {
        let deadline = Instant::now() + SETUP_TIMEOUT;
        loop {
            tokio::time::sleep(POLL).await;
            if classify::forward_failed(&self.stderr.forward_warnings(), local_port) {
                self.stop().await;
                return Setup::PortProblem;
            }
            match self.child.try_wait() {
                Ok(Some(status)) => {
                    let (stdout, stderr) = self.outputs().await;
                    if classify::forward_failed(&self.stderr.forward_warnings(), local_port) {
                        return Setup::PortProblem;
                    }
                    return Setup::Failed(ended(Some(status), &stdout, &stderr));
                }
                Ok(None) => {}
                Err(e) => {
                    self.stop().await;
                    return Setup::Failed(SshError::Io(format!("waiting for ssh: {e}")));
                }
            }
            if self.stderr.started.load(Ordering::SeqCst) && answers(local_port).await {
                return Setup::Open(Box::new(Tunnel {
                    local_port,
                    child: self.child,
                    group: self.group,
                    stdin: self.stdin,
                    stdout: self.stdout,
                    stderr: self.stderr,
                    stderr_task: self.stderr_task,
                    ended: false,
                }));
            }
            if Instant::now() >= deadline {
                // Still logging in (a slow jump host, agent or PAM): another port would not help.
                let logged_in = self.stderr.started.load(Ordering::SeqCst);
                self.stop().await;
                return if logged_in {
                    Setup::PortProblem
                } else {
                    Setup::Failed(SshError::Timeout)
                };
            }
        }
    }

    async fn stop(&mut self) {
        drop(self.stdin.take());
        self.group.kill();
        let _ = self.child.wait().await;
    }

    async fn outputs(&mut self) -> (String, String) {
        outputs(&mut self.stdout, &mut self.stderr_task, &self.stderr).await
    }
}

/// What ssh printed, once its pipes are closed (at most a few seconds: something it started may
/// still hold them).
async fn outputs(
    stdout: &mut Option<JoinHandle<Vec<u8>>>,
    stderr_task: &mut Option<JoinHandle<()>>,
    stderr: &Stderr,
) -> (String, String) {
    let wait = Duration::from_secs(2);
    let out = match stdout.take() {
        Some(task) => match tokio::time::timeout(wait, task).await {
            Ok(Ok(bytes)) => text(&bytes),
            _ => String::new(),
        },
        None => String::new(),
    };
    if let Some(task) = stderr_task.take() {
        let _ = tokio::time::timeout(wait, task).await;
    }
    (out, stderr.snapshot())
}

/// Whether something accepts connections on `127.0.0.1:port`.
async fn answers(port: u16) -> bool {
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    tokio::task::spawn_blocking(move || {
        TcpStream::connect_timeout(&addr, Duration::from_secs(1)).is_ok()
    })
    .await
    .unwrap_or(false)
}

/// The error for an ssh that ended: ssh's own (255) by its stderr, otherwise the remote
/// command's exit, 0 included (it was meant to run until its stdin closed).
fn ended(status: Option<ExitStatus>, stdout: &str, stderr: &str) -> SshError {
    let code = status.and_then(|s| s.code());
    match classify::classify(code, stdout.to_string(), stderr.to_string()) {
        Err(e) => e,
        Ok(_) => classify::remote(code, stdout, stderr),
    }
}

impl Tunnel {
    /// The ssh process's id while it runs, for tests that check it is gone.
    #[cfg(feature = "test-hooks")]
    pub fn ssh_pid(&self) -> Option<u32> {
        self.child.id()
    }

    /// Waits until the forward ends by itself and says why: the connection was lost
    /// ([`SshError::Timeout`] once the keepalives went unanswered, about 12 seconds), or the
    /// remote command exited ([`SshError::Remote`], for example 127 when it was not found).
    pub async fn closed(&mut self) -> SshError {
        let status = self.child.wait().await;
        self.ended = true;
        let (stdout, stderr) = outputs(&mut self.stdout, &mut self.stderr_task, &self.stderr).await;
        match status {
            Ok(status) => ended(Some(status), &stdout, &stderr),
            Err(e) => SshError::Io(format!("waiting for ssh: {e}")),
        }
    }

    /// Ends the forward: the remote command's stdin is closed first, then ssh and everything it
    /// started are ended, and waited for.
    pub async fn close(mut self) {
        if self.ended {
            return;
        }
        drop(self.stdin.take());
        if tokio::time::timeout(CLOSE_GRACE, self.child.wait())
            .await
            .is_err()
        {
            self.group.kill();
            let _ = self.child.wait().await;
        }
        self.ended = true;
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        drop(self.stdin.take());
        if !self.ended && matches!(self.child.try_wait(), Ok(None)) {
            self.group.kill();
        }
    }
}

impl std::fmt::Debug for Tunnel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tunnel")
            .field("local_port", &self.local_port)
            .finish_non_exhaustive()
    }
}
