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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TransferKind {
    File,
    Dir,
    Link,
}
