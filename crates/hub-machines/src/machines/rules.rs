//! What the connection steps decide from what they read: the remote `status --json`, the
//! warnings, why a machine is offline and what the user can do about it, and compatibility.

use hub_base::API_VERSION;
use hub_ssh::{RemoteOs, SshError};
use serde_json::{Value, json};

use super::Reason;
use crate::self_update::Release;

/// The fields of the remote `status --json` the connection uses. Fields an older remote does
/// not print read as "not known": no `hubId`, not bound to the session, linger unknown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RemoteStatus {
    /// The port in the remote's settings (there also while its core is not running).
    pub port: Option<u16>,
    /// Only while the remote core runs (it comes from the remote `core.json`).
    pub hub_id: Option<String>,
    pub bound_to_session: bool,
    pub linger: Option<bool>,
}

/// `None` when the output is not a JSON object.
pub(crate) fn parse_status(stdout: &str) -> Option<RemoteStatus> {
    let value: Value = serde_json::from_str(stdout.trim()).ok()?;
    let obj = value.as_object()?;
    Some(RemoteStatus {
        port: obj
            .get("port")
            .and_then(Value::as_u64)
            .and_then(|p| u16::try_from(p).ok())
            .filter(|p| *p != 0),
        hub_id: obj
            .get("hubId")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .map(str::to_string),
        bound_to_session: obj
            .get("boundToSession")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        linger: obj.get("linger").and_then(Value::as_bool),
    })
}

/// The remote core lives only as long as the hub's SSH session when linger is off (it then
/// cannot outlive the login) or when it is bound to the session; the user is told so.
/// `user` is the SSH login, which `loginctl enable-linger` needs.
pub(crate) fn warnings(linger: Option<bool>, bound_to_session: bool, user: &str) -> Vec<Value> {
    let mut out = Vec::new();
    if linger == Some(false) {
        out.push(json!({"kind": "linger", "user": user}));
    }
    if bound_to_session {
        out.push(json!({"kind": "session_bound"}));
    }
    out
}

/// The build of a program that could not be read.
pub(crate) const UNKNOWN_BUILD: &str = "unknown";

/// The one program [`super::RemoteKind::running_build`] found on the port, or [`UNKNOWN_BUILD`]:
/// nothing found, several different ones, or anything but a SHA-256.
pub(crate) fn build_of(stdout: &str) -> String {
    let mut found: Vec<&str> = stdout.split_whitespace().collect();
    found.dedup();
    match found.as_slice() {
        [hash]
            if hash.len() == 64
                && hash
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) =>
        {
            hash.to_string()
        }
        _ => UNKNOWN_BUILD.to_string(),
    }
}

/// How the program a remote hub runs stands to its official release (PRD-59).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Build {
    Official,
    /// Not official, but the one the user chose to connect to.
    Trusted,
    /// The release could not be asked.
    Unchecked,
    Unofficial,
}

/// What `build` is, given what is known of the release the remote says it is; `trusted` is the
/// machine's `trusted_build`.
pub(crate) fn judge(build: &str, release: &Release, trusted: Option<&str>) -> Build {
    match release {
        Release::Off => Build::Official,
        Release::Hashes(hashes) if hashes.iter().any(|h| h == build) => Build::Official,
        _ if trusted == Some(build) => Build::Trusted,
        // What runs there cannot be read: not a matter of the network.
        Release::Unavailable(_) if build != UNKNOWN_BUILD => Build::Unchecked,
        _ => Build::Unofficial,
    }
}

/// Whether the remote ran a command that is not there: the remote hub's executable is gone.
/// sh says 127; PowerShell names the exception.
fn command_not_found(e: &SshError) -> bool {
    match e {
        SshError::Remote {
            code, stderr_tail, ..
        } => *code == 127 || stderr_tail.contains("CommandNotFoundException"),
        _ => false,
    }
}

/// Why a connection could not be made, from the SSH error of one of its steps.
pub(crate) fn reason_of(e: &SshError) -> Reason {
    match e {
        // A stored target was checked when it was added; one that no longer parses cannot be
        // reached either.
        SshError::Unreachable | SshError::InvalidTarget | SshError::ForwardFailed => {
            Reason::Unreachable
        }
        SshError::Timeout => Reason::Timeout,
        SshError::AuthFailed => Reason::AuthFailed,
        SshError::HostKeyChanged => Reason::HostKeyChanged,
        SshError::HostKeyUnknown => Reason::HostKeyUnknown,
        SshError::SshMissing => Reason::SshMissing,
        e if command_not_found(e) => Reason::HubMissing,
        SshError::Io(_) | SshError::Remote { .. } => Reason::StartFailed,
    }
}

/// Why a machine went offline when its forward ended by itself after it was connected.
pub(crate) fn ended_reason(e: &SshError) -> Reason {
    if command_not_found(e) {
        Reason::HubMissing
    } else {
        Reason::Disconnected
    }
}

/// What the user can do about `reason` besides connecting again (always possible).
pub(crate) fn actions(reason: Option<Reason>) -> Vec<String> {
    let action = match reason {
        Some(Reason::AuthFailed) => "password",
        Some(Reason::HostKeyChanged) => "accept_host_key",
        Some(Reason::HubMissing) => "redeploy",
        Some(Reason::Unofficial) => "trust_build",
        _ => return Vec::new(),
    };
    vec![action.to_string()]
}

/// Whether this core speaks the remote's API.
pub(crate) fn compatible(remote_api: u32) -> bool {
    remote_api == API_VERSION
}

/// The remote system for putting the hub's key there, from the `os` of a machine's row. Only
/// Linux or Windows chooses the command; the rest is not stored.
pub(crate) fn remote_os(os: &str) -> RemoteOs {
    if os == "windows" {
        RemoteOs::Windows {
            build: 0,
            arch: String::new(),
        }
    } else {
        RemoteOs::Linux {
            arch: String::new(),
        }
    }
}
