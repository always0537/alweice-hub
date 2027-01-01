use hub_mask::{mask, mask_within};
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};

use crate::times::When;

const MAX_SUMMARY: usize = 300;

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
    Started,
    Done,
    Nothing,
    Failed,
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
    Started {
        at: i64,
        late: bool,
        session: String,
    },
    Failed {
        why: String,
        problem: Problem,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Now {
    Script,
    Quota,
    Update,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Note {
    pub now: Option<Option<Now>>,
    pub last_check: Option<LastCheck>,
    pub last_run: Option<LastRun>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Report {
    pub run: String,
    pub session: String,
    pub result: RunState,
    pub summary: String,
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
    Untouched,
    Removed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Finished {
    pub kept: Kept,
    pub is_news: bool,
}

impl Runs {
    fn show(&mut self, last: LastRun) {
        if last.run.is_none() {
            self.newest = None;
        }
        let is_told_of = |shown: &LastRun| {
            shown.session.is_some() && last.run.is_some() && shown.run == last.run
        };
        self.shown = Some(match self.shown.take().filter(is_told_of) {
            Some(told) => LastRun {
                at: last.at,
                late: last.late,
                ..told
            },
            None => LastRun {
                why: last.why.as_deref().map(mask),
                ..last
            },
        });
    }

    fn report(&mut self, report: Report, now: i64) -> bool {
        let run = Some(report.run);
        let shown = self.shown.as_ref().filter(|shown| shown.run == run);
        if shown.is_none() && self.newest != run {
            return false;
        }
        self.shown = Some(LastRun {
            at: shown.map_or(now, |shown| shown.at),
            late: shown.is_some_and(|shown| shown.late),
            run,
            state: report.result,
            why: Some(mask_within(&report.summary, MAX_SUMMARY)),
            session: Some(report.session),
        });
        true
    }

    fn show_failed(&mut self, run: &str, why: &str, now: i64) {
        let held_up = self.shown.as_ref();
        let held_up = held_up.filter(|shown| shown.run.as_deref() == Some(run));
        self.show(LastRun {
            run: Some(run.to_string()),
            at: held_up.map_or(now, |shown| shown.at),
            late: false,
            state: RunState::Failed,
            why: Some(why.to_string()),
            session: None,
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

    pub(crate) fn report(&mut self, report: Report, now: i64) -> Kept {
        match self.runs.report(report, now) {
            true => Kept::Changed,
            false => Kept::Untouched,
        }
    }

    pub(crate) fn finish(&mut self, run: &str, outcome: &Outcome, now: i64) -> Finished {
        match outcome {
            Outcome::Nothing => {
                self.last_check = Some(LastCheck {
                    at: now,
                    state: CheckState::Nothing,
                    why: None,
                });
            }
            Outcome::Started { at, late, session } => self.runs.show(LastRun {
                run: Some(run.to_string()),
                at: *at,
                late: *late,
                state: RunState::Started,
                why: None,
                session: Some(session.clone()),
            }),
            Outcome::Failed { why, .. } => self.runs.show_failed(run, why, now),
        }
        let is_news = self.remember_problem(outcome);
        let mut kept = Kept::Changed;
        if self.runs.is_for_this_time {
            match outcome {
                Outcome::Nothing | Outcome::Started { .. } => kept = Kept::Removed,
                Outcome::Failed { why, .. } => drop(self.pause_for(why)),
            }
        }
        Finished { kept, is_news }
    }

    fn remember_problem(&mut self, outcome: &Outcome) -> bool {
        let before = self.last_problem;
        self.last_problem = match outcome {
            Outcome::Nothing | Outcome::Started { .. } => None,
            Outcome::Failed { problem, .. } => Some(*problem),
        };
        self.last_problem.is_some() && self.last_problem != before
    }
}
