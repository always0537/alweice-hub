//! SSH to other machines through the system OpenSSH client (`ssh`, `ssh-keygen`), run as child
//! processes, so the user's own `~/.ssh/config`, jump hosts and ssh-agent apply. Host keys and the
//! hub's own key live in `<data folder>/ssh/`; nothing under `~/.ssh` is written.
//!
//! Remote commands are fixed templates ([`RemoteCmd`]) with checked parameters, never free text.

mod error;
mod remote;
mod secret;
mod target;

pub use error::SshError;
pub use remote::{RemoteCmd, RemoteOs};
pub use secret::Secret;
pub use target::{Target, parse_target};

/// What a remote command printed and how it ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}
