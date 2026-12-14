//! What an `ssh` run's exit code and stderr mean. ssh exits 255 for its own errors and with the
//! remote command's code otherwise. The messages differ between OpenSSH builds (Win32-OpenSSH
//! adds its own prefixes, paths and localized system texts), so only the stable fragments are
//! matched; the unit tests hold the recorded text of both clients.

use crate::{Output, SshError};

#[cfg(test)]
mod tests;

/// How much of each stream a `Remote` error keeps.
pub(crate) const TAIL: usize = 2048;

const HOST_KEY_CHANGED: &[&str] = &[
    "REMOTE HOST IDENTIFICATION HAS CHANGED",
    "has changed and you have requested strict checking",
];
/// Checked after `HOST_KEY_CHANGED`: a changed key ends with the same last line.
const HOST_KEY_UNKNOWN: &[&str] = &["Host key verification failed", "host key is known for"];
const AUTH_FAILED: &[&str] = &["Permission denied", "Too many authentication failures"];
const TIMED_OUT: &[&str] = &["timed out", "Timeout, server", "Operation timed out"];
const UNREACHABLE: &[&str] = &[
    "Could not resolve hostname",
    "Connection refused",
    "No route to host",
    "Network is unreachable",
    "Connection reset",
    "kex_exchange_identification",
];
/// The last `max` bytes of `text`, starting on a character boundary.
pub(crate) fn tail(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut start = text.len() - max;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    text[start..].to_string()
}

fn any(stderr: &str, fragments: &[&str]) -> bool {
    fragments.iter().any(|f| stderr.contains(f))
}

/// The error an ssh exit status 255 with this stderr stands for; `None` when the text is none of
/// ssh's own (the remote command itself exited 255).
pub(crate) fn ssh_failure(stderr: &str) -> Option<SshError> {
    if any(stderr, HOST_KEY_CHANGED) {
        Some(SshError::HostKeyChanged)
    } else if any(stderr, HOST_KEY_UNKNOWN) {
        Some(SshError::HostKeyUnknown)
    } else if any(stderr, AUTH_FAILED) {
        Some(SshError::AuthFailed)
    } else if any(stderr, TIMED_OUT) {
        Some(SshError::Timeout)
    } else if any(stderr, UNREACHABLE) {
        Some(SshError::Unreachable)
    } else {
        None
    }
}

/// Whether ssh says it could not listen on `port` (it keeps running then, with
/// `ExitOnForwardFailure=no`). Only that port counts: a `LocalForward` of the user's config that
/// could not be opened gets the same words with its own port.
pub(crate) fn forward_failed(stderr: &str, port: u16) -> bool {
    stderr.lines().any(|line| {
        line.trim_end()
            == format!("channel_setup_fwd_listener_tcpip: cannot listen to port: {port}")
            || line.starts_with(&format!("bind [127.0.0.1]:{port}: "))
    })
}

/// The remote command's exit as an error; `code` is -1 when ssh was ended by a signal.
pub(crate) fn remote(code: Option<i32>, stdout: &str, stderr: &str) -> SshError {
    SshError::Remote {
        code: code.unwrap_or(-1),
        stdout_tail: tail(stdout, TAIL),
        stderr_tail: tail(stderr, TAIL),
    }
}

/// `Ok` only for exit code 0; 255 is read from stderr; anything else is the remote command's.
pub(crate) fn classify(
    code: Option<i32>,
    stdout: String,
    stderr: String,
) -> Result<Output, SshError> {
    match code {
        Some(0) => Ok(Output {
            code: 0,
            stdout,
            stderr,
        }),
        Some(255) => Err(ssh_failure(&stderr).unwrap_or_else(|| remote(code, &stdout, &stderr))),
        _ => Err(remote(code, &stdout, &stderr)),
    }
}
