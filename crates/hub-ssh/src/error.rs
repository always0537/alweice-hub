use std::fmt;

/// Its text goes to the log and must never hold a password.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SshError {
    InvalidTarget,
    Unreachable,
    Timeout,
    AuthFailed,
    HostKeyChanged,
    /// Also when a jump host's key is not in the user's own `known_hosts`.
    HostKeyUnknown,
    ForwardFailed,
    SshMissing,
    Io(String),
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
