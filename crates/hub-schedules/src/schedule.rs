use hub_mask::{mask, mask_within};
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};

use crate::runs::{Config, Run};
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Again {
    pub run: String,
    pub output: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Waiting {
    pub since: i64,
    pub by_user: bool,
    #[serde(default)]
    pub again: Option<Again>,
}

impl Waiting {
    fn since(since: i64) -> Waiting {
        Waiting {
            since,
            by_user: false,
            again: None,
        }
    }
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
    Waiting,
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
    Offline,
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
            self.waiting.get_or_insert(Waiting::since(since));
        }
        self.checked_until = now;
        come.is_some()
    }

    pub(crate) fn press(&mut self, button: Button, now: i64, zone: &TimeZone) {
        match button {
            Button::Run => {
                let waiting = self.waiting.get_or_insert(Waiting::since(now));
                waiting.by_user = true;
            }
            Button::Pause => {
                self.paused.get_or_insert(Paused { why: None });
                self.forget_the_time();
                self.forget_it_waited();
            }
            Button::Resume if self.paused.take().is_some() => {
                self.checked_until = now;
                if self.is_over(now, zone) {
                    self.waiting.get_or_insert(Waiting::since(now));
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

    pub(crate) fn run_to_go_on_with(&self) -> Option<&str> {
        let again = self.waiting.as_ref()?.again.as_ref()?;
        Some(&again.run)
    }

    pub(crate) fn aim_at(&mut self, target: Target) {
        if target == self.target {
            return;
        }
        self.target = target;
        self.forget_the_run_to_go_on_with();
        self.forget_it_waited();
    }

    pub(crate) fn check_with(&mut self, script: Option<Vec<String>>) {
        if script == self.script {
            return;
        }
        self.script = script;
        self.forget_the_run_to_go_on_with();
    }

    fn forget_the_run_to_go_on_with(&mut self) {
        if let Some(waiting) = &mut self.waiting {
            waiting.again = None;
        }
    }

    fn forget_it_waited(&mut self) {
        self.last_problem
            .take_if(|problem| *problem == Problem::Waiting);
    }

    fn forget_the_time(&mut self) {
        self.waiting.take_if(|waiting| !waiting.by_user);
    }

    pub(crate) fn wait_again(&mut self, run: &Run) -> bool {
        if self.paused.is_some() && !run.by_hand {
            return false;
        }
        let Config { target, script, .. } = &run.config;
        let goes_on = self.target == *target && self.script == *script;
        let meanwhile = self.waiting.take();
        let (since, by_user) = meanwhile.map_or((run.due_at, false), |meanwhile| {
            (meanwhile.since.min(run.due_at), meanwhile.by_user)
        });
        self.waiting = Some(Waiting {
            since,
            by_user: by_user || run.by_hand,
            again: goes_on.then(|| Again {
                run: run.id.clone(),
                output: run.output.clone(),
            }),
        });
        true
    }

    pub(crate) fn waits_for_its_machine(&mut self, why: &str) -> Finished {
        let Some(at) = self.waiting.as_ref().map(|waiting| waiting.since) else {
            return Finished {
                kept: Kept::Untouched,
                is_news: false,
            };
        };
        let run = self.run_to_go_on_with().map(str::to_string);
        let shown_before = self.runs.clone();
        self.runs.show(LastRun {
            run,
            at,
            late: false,
            state: RunState::NotRun,
            why: Some(why.to_string()),
            session: None,
        });
        let before = self.last_problem.replace(Problem::Waiting);
        let is_news = before != Some(Problem::Waiting);
        let is_changed = is_news || self.runs != shown_before;
        Finished {
            kept: if is_changed {
                Kept::Changed
            } else {
                Kept::Untouched
            },
            is_news,
        }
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
