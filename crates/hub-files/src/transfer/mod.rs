//! `/api/files/transfer/*` (PRD-39): what each core does when files go from one machine to
//! another. The source side ([`source`]) lists what to send, reads a file from any offset,
//! hashes it and moves the originals into the trash once they arrived. The target side
//! ([`target`]) checks names and conflicts, writes each file to a part it can go on with,
//! checks its hash and puts it at its name. The transfer engine on this machine calls the same
//! functions directly when this machine is either end (ADR-39-2).

pub mod source;
pub mod target;

use serde::{Deserialize, Serialize};

pub const PLAN_PATH: &str = "/api/files/transfer/plan";
pub const READ_PATH: &str = "/api/files/transfer/read";
pub const HASH_PATH: &str = "/api/files/transfer/hash";
pub const TRASH_PATH: &str = "/api/files/transfer/trash";
pub const CHECK_PATH: &str = "/api/files/transfer/check";
pub const PART_PATH: &str = "/api/files/transfer/part";
pub const FINISH_PATH: &str = "/api/files/transfer/finish";
pub const FILE_PATH: &str = "/api/files/transfer/file";
pub const DISCARD_PATH: &str = "/api/files/transfer/discard";

/// What an item of a transfer is. Anything else (a FIFO, a device) is not sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TransferKind {
    File,
    Dir,
    Link,
}
