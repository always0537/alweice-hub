use hub_base::API_VERSION;
use hub_ssh::{RemoteOs, SshError};
use serde_json::{Value, json};

use super::Reason;
use crate::self_update::Release;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RemoteStatus {
    pub port: Option<u16>,
    pub hub_id: Option<String>,
    pub bound_to_session: bool,
    pub linger: Option<bool>,
}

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

/// With linger off the remote core cannot outlive the login. `user` is the SSH login, which
/// `loginctl enable-linger` needs.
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

pub(crate) const UNKNOWN_BUILD: &str = "unknown";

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Build {
    Official,
    Trusted,
    Unchecked,
    Unofficial,
}

pub(crate) fn judge(build: &str, release: &Release, trusted: Option<&str>) -> Build {
    match release {
        Release::Off => Build::Official,
        Release::Hashes(hashes) if hashes.iter().any(|h| h == build) => Build::Official,
        _ if trusted == Some(build) => Build::Trusted,
        Release::Unavailable(_) if build != UNKNOWN_BUILD => Build::Unchecked,
        _ => Build::Unofficial,
    }
}

/// sh says 127; PowerShell names the exception.
fn command_not_found(e: &SshError) -> bool {
    match e {
        SshError::Remote {
            code, stderr_tail, ..
        } => *code == 127 || stderr_tail.contains("CommandNotFoundException"),
        _ => false,
    }
}

pub(crate) fn reason_of(e: &SshError) -> Reason {
    match e {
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

pub(crate) fn ended_reason(e: &SshError) -> Reason {
    if command_not_found(e) {
        Reason::HubMissing
    } else {
        Reason::Disconnected
    }
}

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

pub(crate) fn compatible(remote_api: u32) -> bool {
    remote_api == API_VERSION
}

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
