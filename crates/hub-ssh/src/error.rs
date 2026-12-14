use std::fmt;

/// Why an SSH call failed. `Display` is an English line for the log; it never holds a password.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SshError {
    /// The target is not `host`, `user@host`, `user@host:port` or `user@[v6]:port`.
    InvalidTarget,
    /// The host name does not resolve, or nothing answers on the port.
    Unreachable,
    /// Connecting, the remote command, or the keepalive took too long.
    Timeout,
    /// The host refused every key (and the password, when one was given).
    AuthFailed,
    /// The host's key is not the one the hub pinned.
    HostKeyChanged,
    /// The hub has no key pinned for the host, or a jump host's key is not in the user's own
    /// `known_hosts`.
    HostKeyUnknown,
    /// The local end of a port forward could not be opened.
    ForwardFailed,
    /// There is no `ssh` (or `ssh-keygen`), or it is too old for what was asked.
    SshMissing,
    /// Reading or writing the hub's own files (`known_hosts`, its key) failed.
    Io(String),
    /// The remote command ran and exited with `code`; the tails are the last 2 KB of its output.
    Remote {
        code: i32,
        stdout_tail: String,
        stderr_tail: String,
    },
}

impl fmt::Display for SshError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SshError::InvalidTarget => f.write_str("not a valid SSH target"),
            SshError::Unreachable => f.write_str("the host cannot be reached"),
            SshError::Timeout => f.write_str("the SSH connection timed out"),
            SshError::AuthFailed => f.write_str("the host refused to log in"),
            SshError::HostKeyChanged => f.write_str("the host key has changed"),
            SshError::HostKeyUnknown => f.write_str(
                "the host key is not known; when going through a jump host, run ssh to the jump \
                 host once in a terminal first",
            ),
            SshError::ForwardFailed => f.write_str("the local port forward could not be opened"),
            SshError::SshMissing => {
                f.write_str("OpenSSH (ssh 8.4 or later) was not found on this machine")
            }
            SshError::Io(reason) => write!(f, "cannot read or write the hub's SSH files: {reason}"),
            SshError::Remote {
                code, stderr_tail, ..
            } => {
                write!(f, "the remote command exited with {code}")?;
                let last = stderr_tail.trim();
                if !last.is_empty() {
                    write!(f, ": {last}")?;
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for SshError {}
