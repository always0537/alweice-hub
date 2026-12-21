//! `/api/files/transfer/*` (PRD-39): what each core does when files go from one machine to
//! another. The source side ([`source`]) lists what to send, reads a file from any offset,
//! hashes it and moves the originals into the trash once they arrived. The transfer engine on
//! this machine calls the same functions directly when this machine is the source (ADR-39-2).

pub(crate) mod source;
pub(crate) mod target;

use serde::Serialize;

pub(crate) const PLAN_PATH: &str = "/api/files/transfer/plan";
pub(crate) const READ_PATH: &str = "/api/files/transfer/read";
pub(crate) const HASH_PATH: &str = "/api/files/transfer/hash";
pub(crate) const TRASH_PATH: &str = "/api/files/transfer/trash";

/// What an item of a transfer is. Anything else (a FIFO, a device) is not sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum TransferKind {
    File,
    Dir,
    Link,
}
