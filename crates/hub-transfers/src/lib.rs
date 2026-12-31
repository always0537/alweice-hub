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
pub(crate) mod wait;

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

pub const MIGRATIONS: &[Migration] = &[Migration {
    number: 19,
    sql: include_str!("../migrations/0019_transfers.sql"),
}];

pub type TransferId = String;

pub struct Deps {
    pub files: FilesState,
    pub machines: Machines,
    pub datalinks: DataLinks,
    pub push: Arc<Push>,
}

pub async fn assemble(
    env: &PartEnv,
    deps: Deps,
    hooks: Hooks,
) -> Result<Part<TransfersState>, String> {
    let (push, machines) = (deps.push.clone(), deps.machines.clone());
    let state = TransfersState::new(env, deps, &hooks);
    let transfers = state.transfers.clone();
    push::spawn_transfers(push, transfers.notices(), machines, env.closing.clone());
    Ok(Part {
        router: api::routes().with_state(state.clone()),
        state,
        stop: Box::new(move || Box::pin(async move { transfers.stop_all() })),
    })
}
