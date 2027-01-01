use hub_mask::mask;
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};

use crate::times::When;

const WAS_STOPPED: &str = "The run was stopped.";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InFolder {
    pub cwd: String,
    pub agent_id: String,
    pub agent_name: String,
    pub model: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Work {
    Session(String),
    Folder(InFolder),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    pub machine: String,
    pub machine_name: String,
    pub work: Work,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paused {
    pub why: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Waiting {
    pub since: i64,
    pub by_user: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckState {
    Nothing,
    Work,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastCheck {
    pub at: i64,
    pub state: CheckState,
    pub why: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    Working,
    Done,
    Failed,
    Stopped,
    NotRun,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastRun {
    pub run: Option<String>,
    pub at: i64,
    pub late: bool,
    pub state: RunState,
    pub why: Option<String>,
    pub session: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Runs {
    pub(crate) newest: Option<String>,
    pub(crate) is_for_this_time: bool,
    pub(crate) shown: Option<LastRun>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Problem {
    ScriptFailed,
    TargetGone,
    Offline,
    CannotStart,
    CutOff,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    Done,
    Stopped,
    Failed {
        why: String,
        problem: Option<Problem>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Now {
    Script,
    Working,
    NeedsYou,
    AfterLast,
    Quota,
    Update,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Note {
    pub now: Option<Option<Now>>,
    pub last_check: Option<LastCheck>,
    pub last_run: Option<LastRun>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Run,
    Pause,
    Resume,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Schedule {
    pub id: String,
    pub name: String,
    pub task: String,
    pub when: When,
    pub target: Target,
    pub script: Option<Vec<String>>,
    pub script_minutes: u32,
    pub checked_until: i64,
    pub paused: Option<Paused>,
    pub waiting: Option<Waiting>,
    pub last_check: Option<LastCheck>,
    pub(crate) runs: Runs,
    pub(crate) last_problem: Option<Problem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kept {
    Changed,
    Removed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Finished {
    pub kept: Kept,
    pub is_news: bool,
}

impl Runs {
    fn is_older(&self, run: &str) -> bool {
        let is_shown = self.shown.as_ref().and_then(|shown| shown.run.as_deref()) == Some(run);
        !is_shown && self.newest.as_deref() != Some(run)
    }

    fn show(&mut self, last: LastRun) {
        match &last.run {
            Some(run) if self.is_older(run) => return,
            Some(_) => {}
            None => self.newest = None,
        }
        let why = last.why.as_deref().map(mask);
        self.shown = Some(LastRun { why, ..last });
    }

    fn end(&mut self, run: &str, state: RunState, why: Option<&str>, now: i64) {
        let begun = self.shown.clone();
        let begun = begun.filter(|shown| shown.run.as_deref() == Some(run));
        let begun = begun.unwrap_or_else(|| LastRun {
            run: Some(run.to_string()),
            at: now,
            late: false,
            state,
            why: None,
            session: None,
        });
        self.show(LastRun {
            state,
            why: why.map(str::to_string),
            ..begun
        });
    }
}

impl Schedule {
    pub fn last_run(&self) -> Option<&LastRun> {
        self.runs.shown.as_ref()
    }

    pub(crate) fn look(&mut self, now: i64, zone: &TimeZone) -> bool {
        if self.paused.is_some() {
            return false;
        }
        let come = self.when.next(self.checked_until, zone);
        let come = come.filter(|at| *at <= now);
        if let Some(since) = come {
            self.waiting.get_or_insert(Waiting {
                since,
                by_user: false,
            });
        }
        self.checked_until = now;
        come.is_some()
    }

    pub(crate) fn press(&mut self, button: Button, now: i64, zone: &TimeZone) {
        match button {
            Button::Run => {
                let since = self.waiting.map_or(now, |waiting| waiting.since);
                self.waiting = Some(Waiting {
                    since,
                    by_user: true,
                });
            }
            Button::Pause => {
                self.paused.get_or_insert(Paused { why: None });
                self.forget_the_time();
            }
            Button::Resume if self.paused.take().is_some() => {
                self.checked_until = now;
                if self.is_over(now, zone) {
                    self.waiting.get_or_insert(Waiting {
                        since: now,
                        by_user: false,
                    });
                }
            }
            Button::Resume => {}
        }
    }

    pub(crate) fn begin(&mut self, run: &str, now: i64, zone: &TimeZone) -> bool {
        if self.waiting.take().is_none() {
            return false;
        }
        self.runs.newest = Some(run.to_string());
        self.runs.is_for_this_time = self.is_over(now, zone);
        if self.runs.is_for_this_time {
            self.checked_until = now;
        }
        true
    }

    pub(crate) fn come_at(&mut self, when: When, now: i64) {
        if when == self.when {
            return;
        }
        self.when = when;
        self.checked_until = now;
        self.runs.is_for_this_time = false;
        self.forget_the_time();
    }

    fn forget_the_time(&mut self) {
        self.waiting = self.waiting.filter(|waiting| waiting.by_user);
    }

    fn is_over(&self, now: i64, zone: &TimeZone) -> bool {
        matches!(self.when, When::At(_)) && self.when.next(now, zone).is_none()
    }

    pub(crate) fn pause_for(&mut self, why: &str) -> bool {
        let told = self.paused.as_ref().and_then(|paused| paused.why.as_ref());
        let is_news = told.is_none();
        self.paused = Some(Paused {
            why: Some(mask(why)),
        });
        self.forget_the_time();
        is_news
    }

    pub(crate) fn note(&mut self, last_check: Option<LastCheck>, last_run: Option<LastRun>) {
        if let Some(check) = last_check {
            let why = check.why.as_deref().map(mask);
            self.last_check = Some(LastCheck { why, ..check });
        }
        if let Some(run) = last_run {
            self.runs.show(run);
        }
    }

    pub(crate) fn finish(&mut self, run: &str, outcome: &Outcome, now: i64) -> Finished {
        let is_newest = self.runs.newest.as_deref() == Some(run);
        let ends_it = is_newest && self.runs.is_for_this_time;
        let (state, why) = match outcome {
            Outcome::Nothing => (None, None),
            Outcome::Done => (Some(RunState::Done), None),
            Outcome::Stopped => (Some(RunState::Stopped), None),
            Outcome::Failed { why, .. } => (Some(RunState::Failed), Some(why.as_str())),
        };
        match state {
            Some(state) => self.runs.end(run, state, why, now),
            None => {
                self.last_check = Some(LastCheck {
                    at: now,
                    state: CheckState::Nothing,
                    why: None,
                });
            }
        }
        let is_news = self.remember_problem(outcome);
        let mut kept = Kept::Changed;
        if ends_it {
            match outcome {
                Outcome::Nothing | Outcome::Done => kept = Kept::Removed,
                Outcome::Stopped | Outcome::Failed { .. } => {
                    self.pause_for(why.unwrap_or(WAS_STOPPED));
                }
            }
        }
        Finished { kept, is_news }
    }

    fn remember_problem(&mut self, outcome: &Outcome) -> bool {
        let before = self.last_problem;
        match outcome {
            Outcome::Nothing | Outcome::Done => self.last_problem = None,
            Outcome::Failed { problem, .. } => self.last_problem = problem.or(before),
            Outcome::Stopped => {}
        }
        self.last_problem.is_some() && self.last_problem != before
    }
}
