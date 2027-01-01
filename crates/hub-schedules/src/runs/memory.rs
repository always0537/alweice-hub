use std::collections::{HashMap, HashSet};

use super::{Run, Stage};
use crate::schedule::Now;

pub(super) struct Kept {
    pub run: Run,
    pub held_up: Option<Now>,
    pub waits_for_user: Option<bool>,
    pub is_over: bool,
}

#[derive(Default)]
pub(super) struct Memory {
    pub runs: HashMap<String, Kept>,
    pub looked_at: HashSet<String>,
    pub held_up: HashMap<String, Now>,
}

impl Kept {
    pub(super) fn new(run: Run) -> Kept {
        Kept {
            run,
            waits_for_user: None,
            held_up: None,
            is_over: false,
        }
    }

    fn blocks(&self) -> bool {
        match self.run.stage {
            Stage::Script | Stage::Starting | Stage::Working => !self.run.given_up && !self.is_over,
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
        let held_up = self.held_up.get(schedule).copied();
        held_up.filter(|_| is_due).or_else(|| {
            let goes_on = self.of(schedule).filter(|kept| !kept.is_over);
            let waits = goes_on.filter_map(|kept| kept.waits_for_user);
            let needs_you = waits.reduce(|one, other| one || other)?;
            Some(if needs_you {
                Now::NeedsYou
            } else {
                Now::Working
            })
        })
    }
}
