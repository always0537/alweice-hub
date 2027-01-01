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
    pub(super) fn new(run: Run) -> Kept {
        Kept { run, held_up: None }
    }

    fn now(&self) -> Option<Now> {
        self.held_up.or(match self.run.stage {
            Stage::Script => Some(Now::Script),
            Stage::Starting => None,
        })
    }
}

impl Memory {
    fn of(&self, schedule: &str) -> Option<&Kept> {
        let mut runs = self.runs.values();
        runs.find(|kept| kept.run.schedule == schedule)
    }

    pub(super) fn is_blocked(&self, schedule: &str) -> bool {
        self.of(schedule).is_some()
    }

    pub(super) fn now_of(&self, schedule: &str, is_due: bool) -> Option<Now> {
        match self.of(schedule) {
            Some(kept) => kept.now(),
            None => self.held_up.get(schedule).copied().filter(|_| is_due),
        }
    }
}
