use std::io;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt};

use crate::{ProcessGroup, spawn_grouped_tied};

/// On Linux dropping a [`ProcessGroup`] leaves the processes running.
pub struct KillOnDrop(pub ProcessGroup);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        self.0.kill();
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finished {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// `None` after a timeout, or when a signal ended it (Linux).
    pub code: Option<i32>,
    pub timed_out: bool,
}

/// On Linux the command is tied to the thread that starts it, so poll this on a Tokio worker,
/// never inside `spawn_blocking`.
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

#[cfg(test)]
mod tests;
