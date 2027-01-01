mod hooks;
#[cfg(test)]
mod rig;
pub mod schedule;
mod state;
mod store;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
pub mod times;
mod view;

use axum::Router;
use hub_base::paths::PathRule;
use hub_base::store::Migration;
use hub_base::{Part, PartEnv};
use hub_machines::MachinesState;
use hub_teams::TeamsState;

pub use hooks::Hooks;
pub use state::{Due, SchedulesState, begin};

pub const MIGRATIONS: &[Migration] = &[Migration {
    number: 44,
    sql: include_str!("../migrations/0044_schedules.sql"),
}];

pub fn rules() -> Vec<PathRule> {
    Vec::new()
}

pub struct Deps {
    pub machines: MachinesState,
    pub teams: TeamsState,
}

pub async fn assemble(
    env: &PartEnv,
    deps: Deps,
    hooks: Hooks,
) -> Result<Part<SchedulesState>, String> {
    Ok(Part {
        router: Router::new(),
        state: SchedulesState::new(env, &deps, hooks),
        stop: Box::new(|| Box::pin(async {})),
    })
}
