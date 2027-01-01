mod api;
mod caller;
mod folders;
mod hooks;
#[cfg(test)]
mod rig;
pub mod schedule;
pub mod scripts;
mod state;
mod store;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
pub mod times;
mod tools;
mod view;
mod wish;

use std::sync::Arc;

use hub_base::paths::PathMatch::{Exact, Prefix};
use hub_base::paths::{Forward, PathRule};
use hub_base::store::Migration;
use hub_base::{Part, PartEnv};
use hub_machines::MachinesState;
use hub_teams::TeamsState;

pub use folders::FoldersHere;
pub use hooks::Hooks;
pub use state::{Due, SchedulesState};

pub const MIGRATIONS: &[Migration] = &[Migration {
    number: 44,
    sql: include_str!("../migrations/0044_schedules.sql"),
}];

pub fn rules() -> Vec<PathRule> {
    [Exact("/api/schedules"), Prefix("/api/schedules/")]
        .map(|path| PathRule {
            forward: Forward::Refused,
            ..PathRule::new(path)
        })
        .to_vec()
}

pub struct Deps {
    pub machines: MachinesState,
    pub teams: TeamsState,
    pub folders: Arc<dyn FoldersHere>,
}

pub async fn assemble(
    env: &PartEnv,
    deps: Deps,
    hooks: Hooks,
) -> Result<Part<SchedulesState>, String> {
    let state = SchedulesState::new(env, deps, hooks);
    let scripts = state.scripts().clone();
    Ok(Part {
        router: api::routes().with_state(state.clone()),
        stop: Box::new(move || Box::pin(async move { scripts.stop().await })),
        state,
    })
}
