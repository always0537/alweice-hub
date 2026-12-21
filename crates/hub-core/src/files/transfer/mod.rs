//! `/api/files/transfer/*` (PRD-39): what each core does when files go from one machine to
//! another. The source side ([`source`]) lists what to send, reads a file from any offset,
//! hashes it and moves the originals into the trash once they arrived. The target side
//! ([`target`]) checks names and conflicts, writes each file to a part it can go on with,
//! checks its hash and puts it at its name. The transfer engine on this machine calls the same
//! functions directly when this machine is either end (ADR-39-2).

pub(crate) mod source;
pub(crate) mod target;

use serde::{Deserialize, Serialize};

pub(crate) const PLAN_PATH: &str = "/api/files/transfer/plan";
pub(crate) const READ_PATH: &str = "/api/files/transfer/read";
pub(crate) const HASH_PATH: &str = "/api/files/transfer/hash";
pub(crate) const TRASH_PATH: &str = "/api/files/transfer/trash";
pub(crate) const CHECK_PATH: &str = "/api/files/transfer/check";
pub(crate) const PART_PATH: &str = "/api/files/transfer/part";
pub(crate) const FINISH_PATH: &str = "/api/files/transfer/finish";
pub(crate) const FILE_PATH: &str = "/api/files/transfer/file";
pub(crate) const DISCARD_PATH: &str = "/api/files/transfer/discard";

/// What an item of a transfer is. Anything else (a FIFO, a device) is not sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum TransferKind {
    File,
    Dir,
    Link,
}
