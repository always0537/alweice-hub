//! Waiting for a machine a transfer cannot use now (I16).

use serde_json::{Value, json};

use crate::machines::MachineId;
use crate::machines::datalink::LinkError;

/// The transfer was cancelled while it waited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Cancelled;

/// A transfer's `wait` while machine `m` cannot be used for `e`.
pub(crate) fn reason(m: &MachineId, e: &LinkError) -> Value {
    let (machine, why, need) = match e {
        LinkError::MachineOffline => (m.as_str(), "offline", None),
        LinkError::Updating => (m.as_str(), "updating", None),
        LinkError::Tunnel(_) => (m.as_str(), "link", None),
        LinkError::Incompatible { need, older } => (older.as_str(), "incompatible", Some(need)),
    };
    json!({"machine": machine, "why": why, "need": need})
}

/// A transfer's `wait` while a file to or from machine `m` keeps breaking off (detail 6).
pub(crate) fn link_reason(m: &MachineId) -> Value {
    json!({"machine": m, "why": "link", "need": null})
}
