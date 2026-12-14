use std::ffi::{OsStr, OsString};
use std::io;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt};

use crate::SshError;

#[cfg(test)]
mod tests;

/// How much of each output stream is kept: the last 64 KB (the end of a long output is where an
/// error is).
pub(crate) const OUTPUT_LIMIT: usize = 64 * 1024;

/// A finished run: the exit code (`None` when ended by a signal) and the kept output.
#[derive(Debug)]
pub(crate) struct Finished {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

/// The error for a program that could not be started.
pub(crate) fn spawn_error(e: io::Error) -> SshError {
    if e.kind() == io::ErrorKind::NotFound {
        SshError::SshMissing
    } else {
        SshError::Io(format!("cannot start ssh: {e}"))
    }
}

/// Reads `reader` to its end, keeping the last `limit` bytes.
pub(crate) async fn read_tail<R: AsyncRead + Unpin>(mut reader: R, limit: usize) -> Vec<u8> {
    let mut kept: Vec<u8> = Vec::new();
    let mut chunk = vec![0u8; 8192];
    loop {
        match reader.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                kept.extend_from_slice(&chunk[..n]);
                if kept.len() > 2 * limit {
                    kept.drain(..kept.len() - limit);
                }
            }
        }
    }
    if kept.len() > limit {
        kept.drain(..kept.len() - limit);
    }
    kept
}

/// Bytes as text; a cut at the front of a UTF-8 character is dropped.
pub(crate) fn text(mut bytes: &[u8]) -> String {
    while let Some((&first, rest)) = bytes.split_first() {
        if first & 0b1100_0000 != 0b1000_0000 {
            break;
        }
        bytes = rest;
    }
    String::from_utf8_lossy(bytes).into_owned()
}

/// Runs `program args` with stdin on the null device, in a process group tied to this process,
/// and waits at most `timeout`; then the whole group is killed and the result is `Timeout`.
pub(crate) async fn run(
    program: &Path,
    args: Vec<OsString>,
    env: &[(&str, &OsStr)],
    timeout: Duration,
) -> Result<Finished, SshError> {
    let mut cmd = tokio::process::Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    for (name, value) in env {
        cmd.env(name, value);
    }
    let (mut child, group) = hub_platform::spawn_grouped_tied(cmd).map_err(spawn_error)?;
    let stdout = child.stdout.take().expect("stdout is piped");
    let stderr = child.stderr.take().expect("stderr is piped");
    let finish = async {
        let (status, out, err) = tokio::join!(
            child.wait(),
            read_tail(stdout, OUTPUT_LIMIT),
            read_tail(stderr, OUTPUT_LIMIT)
        );
        (status, out, err)
    };
    match tokio::time::timeout(timeout, finish).await {
        Ok((status, out, err)) => {
            let status = status.map_err(|e| SshError::Io(format!("waiting for ssh: {e}")))?;
            Ok(Finished {
                code: status.code(),
                stdout: text(&out),
                stderr: text(&err),
            })
        }
        Err(_) => {
            group.kill();
            let _ = tokio::time::timeout(Duration::from_secs(5), child.wait()).await;
            Err(SshError::Timeout)
        }
    }
}
