//! File transfers between machines (PRD-39): the engine on this machine that runs one transfer
//! from machine X to machine Y file by file ([`run`]), and its wait for a machine that cannot be
//! used ([`wait`]). Either end is this machine or a remote one; a transfer between two remote
//! machines goes through this one (decision 9).

pub mod api;
mod errors;
#[cfg(test)]
pub(crate) mod fake;
mod hooks;
pub(crate) mod plan;
pub mod push;
pub mod queue;
pub mod run;
mod state;
#[cfg(test)]
mod store;
#[cfg(any(test, feature = "test-hooks"))]
pub mod testing;
pub mod wait;

use std::sync::Arc;

use hub_base::store::Migration;
use hub_files::FilesState;
use hub_machines::machines::Machines;
use hub_machines::machines::datalink::DataLinks;
use hub_machines::push::Push;

pub use hooks::Hooks;
pub use state::TransfersInner;

/// See `migrations/README.md`.
pub const MIGRATIONS: &[Migration] = &[Migration {
    number: 19,
    sql: include_str!("../migrations/0019_transfers.sql"),
}];

/// A transfer's id: a ULID. Its files' ids are `<id>-<seq>`.
pub type TransferId = String;

/// What this part needs of others.
pub struct Deps {
    /// This machine's files, as one end of a transfer.
    pub files: FilesState,
    pub machines: Machines,
    pub datalinks: DataLinks,
    /// Where the ends and the stuck waits go out.
    pub push: Arc<Push>,
}
