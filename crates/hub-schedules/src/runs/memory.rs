use std::collections::{HashMap, HashSet};

use super::{Run, Stage};
use crate::schedule::Now;

pub(super) struct Kept {
    pub run: Run,
    pub held_up: Option<Now>,
}

#[derive(Default)]
pub(super) struct Memory {
    pub runs: HashMap<String, Kept>,
    pub looked_at: HashSet<String>,
    pub held_up: HashMap<String, Now>,
}

impl Kept {
    fn blocks(&self) -> bool {
        match self.run.stage {
            Stage::Script | Stage::Starting | Stage::Working => !self.run.given_up,
            Stage::WaitingUser => false,
        }
    }
}

impl Memory {
    fn of<'a>(&'a self, schedule: &'a str) -> impl Iterator<Item = &'a Kept> {
        let runs = self.runs.values();
        runs.filter(move |kept| kept.run.schedule == schedule)
    }

    pub(super) fn is_blocked(&self, schedule: &str) -> bool {
        self.of(schedule).any(Kept::blocks)
    }

    pub(super) fn now_of(&self, schedule: &str, is_due: bool) -> Option<Now> {
        if let Some(blocking) = self.of(schedule).find(|kept| kept.blocks()) {
            return Some(match blocking.run.stage {
                _ if let Some(now) = blocking.held_up => now,
                _ if is_due => Now::AfterLast,
                Stage::Script => Now::Script,
                Stage::Starting | Stage::Working | Stage::WaitingUser => Now::Working,
            });
        }
        self.held_up.get(schedule).copied().filter(|_| is_due)
    }
}
