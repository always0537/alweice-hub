//! Running a command once and keeping what it printed: shared by the crates that run a CLI for
//! one answer.

use std::io;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt};

use crate::{ProcessGroup, spawn_grouped_tied};

/// Kills the group when dropped: on Linux dropping a [`ProcessGroup`] leaves the processes
/// running, and this also covers a future being dropped before the run is over.
pub struct KillOnDrop(pub ProcessGroup);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        self.0.kill();
    }
}

/// What a command run with [`run_once`] left behind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finished {
    /// The first `keep` bytes it printed; what came before a timeout is here too.
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// `None` after a timeout, or when a signal ended it (Linux).
    pub code: Option<i32>,
    pub timed_out: bool,
}

/// Runs `cmd` to its end, or for at most `limit`, with nothing on stdin. Keeps the first `keep`
/// bytes of stdout and of stderr each; the rest is read and thrown away, so the command never
/// blocks on a full pipe. `Err` only when it could not be run; an exit code other than 0 is for
/// the caller to judge.
///
/// The run is over when the command has exited and both pipes are closed, so a helper process
/// that holds one keeps this waiting until `limit`. Everything the command started has been
/// killed when this returns, and when the future is dropped half way.
///
/// The command also ends when this process does ([`spawn_grouped_tied`]). On Linux that ties it
/// to the thread that starts it, so poll this on a Tokio worker, never inside `spawn_blocking`.
///
/// Like [`crate::spawn_grouped`], a plain function without a fake: tests replace the program.
pub async fn run_once(
    mut cmd: tokio::process::Command,
    limit: Duration,
    keep: usize,
) -> io::Result<Finished> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let (mut child, group) = spawn_grouped_tied(cmd)?;
    let group = KillOnDrop(group);

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    // The buffers live out here so that what was read before a timeout is still there after
    // the reading future is dropped.
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let ended = tokio::time::timeout(limit, async {
        let (status, (), ()) = tokio::join!(
            child.wait(),
            drain(stdout_pipe, &mut stdout, keep),
            drain(stderr_pipe, &mut stderr, keep),
        );
        status
    })
    .await;
    drop(group);

    let (code, timed_out) = match ended {
        Ok(status) => (status?.code(), false),
        Err(_) => (None, true),
    };
    Ok(Finished {
        stdout,
        stderr,
        code,
        timed_out,
    })
}

/// Reads `pipe` to its end, appending to `kept` until it holds `keep` bytes.
async fn drain(pipe: Option<impl AsyncRead + Unpin>, kept: &mut Vec<u8>, keep: usize) {
    let Some(mut pipe) = pipe else { return };
    let mut chunk = [0u8; 8192];
    while let Ok(n) = pipe.read(&mut chunk).await
        && n > 0
    {
        let room = keep.saturating_sub(kept.len());
        kept.extend_from_slice(&chunk[..n.min(room)]);
    }
}
