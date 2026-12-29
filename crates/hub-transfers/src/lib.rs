//! File transfers between machines (PRD-39): the engine on this machine that runs one transfer
//! from machine X to machine Y file by file ([`run`]), and its wait for a machine that cannot be
//! used ([`wait`]). Either end is this machine or a remote one; a transfer between two remote
//! machines goes through this one (decision 9). [`assemble`] makes the part.

pub(crate) mod api;
mod errors;
#[cfg(test)]
pub(crate) mod fake;
mod hooks;
pub(crate) mod plan;
pub(crate) mod push;
pub(crate) mod queue;
mod rules;
pub(crate) mod run;
mod state;
#[cfg(test)]
mod store;
#[cfg(any(test, feature = "test-hooks"))]
pub mod testing;
pub mod wait;

use std::sync::Arc;

use hub_base::store::Migration;
use hub_base::{Part, PartEnv};
use hub_files::FilesState;
use hub_machines::machines::Machines;
use hub_machines::machines::datalink::DataLinks;
use hub_machines::push::Push;

pub use hooks::Hooks;
pub use rules::rules;
pub use state::{TransfersInner, TransfersState};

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

/// Makes the part. The transfers of the run before this one go on once [`TransfersState::start_up`]
/// is called. Its stop comes before anything else stops: an engine must write nothing once another
/// core may run on the same data.
pub async fn assemble(
    env: &PartEnv,
    deps: Deps,
    hooks: Hooks,
) -> Result<Part<TransfersState>, String> {
    let (push, machines) = (deps.push.clone(), deps.machines.clone());
    let state = TransfersState::new(env, deps, &hooks);
    let transfers = state.transfers.clone();
    // Taken before `start_up`: a transfer it carries on with may end before a task would get to
    // subscribe.
    push::spawn_transfers(push, transfers.notices(), machines, env.closing.clone());
    Ok(Part {
        router: api::routes().with_state(state.clone()),
        state,
        stop: Box::new(move || Box::pin(async move { transfers.stop_all() })),
    })
}
