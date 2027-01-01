mod api;
mod caller;
mod folders;
mod hooks;
mod report;
#[cfg(test)]
mod rig;
mod runs;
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

use hub_base::paths::PathMatch::{Exact, Prefix, SegmentsThenAny};
use hub_base::paths::{Forward, Limit, MESSAGE_BODY_LIMIT, PathRule};
use hub_base::store::Migration;
use hub_base::{Part, PartEnv};
use hub_machines::MachinesState;
use hub_teams::TeamsState;
use serde_json::Value;
use tokio::sync::mpsc::UnboundedSender;

pub use folders::FoldersHere;
pub use hooks::Hooks;
pub use state::{Due, SchedulesState};

pub const MIGRATIONS: &[Migration] = &[
    Migration {
        number: 44,
        sql: include_str!("../migrations/0044_schedules.sql"),
    },
    Migration {
        number: 45,
        sql: include_str!("../migrations/0045_schedule_runs.sql"),
    },
];

pub fn rules() -> Vec<PathRule> {
    let refused = |path| PathRule {
        forward: Forward::Refused,
        ..PathRule::new(path)
    };
    vec![
        refused(Exact("/api/schedules")),
        refused(Prefix("/api/schedules/")),
        PathRule {
            limit: Some(Limit {
                bytes: MESSAGE_BODY_LIMIT,
                forwarded: false,
            }),
            ..refused(SegmentsThenAny(&["api", "schedule-scripts"]))
        },
    ]
}

pub struct Deps {
    pub machines: MachinesState,
    pub teams: TeamsState,
    pub folders: Arc<dyn FoldersHere>,
    pub notices: UnboundedSender<Value>,
}

pub async fn assemble(
    env: &PartEnv,
    deps: Deps,
    hooks: Hooks,
) -> Result<Part<SchedulesState>, String> {
    let state = SchedulesState::new(env, deps, hooks);
    let scripts = state.scripts().clone();
    Ok(Part {
        router: api::routes()
            .with_state(state.clone())
            .merge(scripts::api::routes().with_state(scripts.clone())),
        stop: Box::new(move || Box::pin(async move { scripts.stop().await })),
        state,
    })
}
