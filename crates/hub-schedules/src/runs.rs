use serde::{Deserialize, Serialize};

use crate::schedule::{Schedule, Target};

pub(crate) mod store;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Config {
    pub name: String,
    pub task: String,
    pub target: Target,
    pub script: Option<Vec<String>>,
    pub script_minutes: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stage {
    Script,
    Starting,
    Working,
    WaitingUser,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Run {
    pub id: String,
    pub schedule: String,
    pub config: Config,
    pub stage: Stage,
    pub output: Option<String>,
    pub session: Option<String>,
    pub due_at: i64,
    pub by_hand: bool,
    pub started_at: i64,
    pub given_up: bool,
}

impl From<&Schedule> for Config {
    fn from(schedule: &Schedule) -> Config {
        Config {
            name: schedule.name.clone(),
            task: schedule.task.clone(),
            target: schedule.target.clone(),
            script: schedule.script.clone(),
            script_minutes: schedule.script_minutes,
        }
    }
}

#[cfg(test)]
mod tests;
