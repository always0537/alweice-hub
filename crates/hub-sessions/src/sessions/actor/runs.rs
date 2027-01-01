use hub_agent_base::session::TurnEnd;

use super::{Actor, Queued};
use crate::sessions::SessionError;
use crate::sessions::live::EndedBy;
use crate::sessions::returns::Returning;
use crate::sessions::runs::RunEnd;

pub(super) enum RunsWith {
    Own(Option<String>),
    ToGoOn(Vec<String>),
}

impl Actor {
    pub(super) async fn run_read(&mut self, queued: &Queued) {
        if queued.asks_to_go_on() {
            let runs = std::mem::take(&mut self.runs_to_go_on);
            self.runs.extend(runs);
        }
        if let Some(run) = &queued.run
            && !self.runs.contains(run)
        {
            self.runs.push(run.clone());
            self.sessions.note_run_read(run).await;
        }
    }

    pub(super) async fn runs_turn_over(&mut self, end: &TurnEnd) {
        let (stopping, shutting_down) = {
            let live = self.sessions.live();
            (live.stopping_of(&self.id), live.shutting_down)
        };
        if shutting_down || (self.ending && *end != TurnEnd::Done) {
            return;
        }
        let end = match end {
            TurnEnd::Interrupted => RunEnd::STOPPED,
            _ if stopping.is_followed_by_more() => {
                self.runs_to_go_on.append(&mut self.runs);
                return;
            }
            TurnEnd::Error { message } => RunEnd::failed(Some(message.clone())),
            TurnEnd::Done if stopping.is_asked() => RunEnd::STOPPED,
            TurnEnd::Done => RunEnd::DONE,
        };
        let runs = std::mem::take(&mut self.runs);
        self.sessions.end_runs(runs, end).await;
    }

    pub(super) fn runs_wait_to_go_on(&mut self) {
        self.runs_to_go_on.append(&mut self.runs);
        self.sessions.live().is_told_to_go_on(&self.id);
    }

    pub(super) fn runs_come_back(&mut self, cut: Vec<String>, returning: &Returning) {
        let is_unread = |run: &String| {
            let mut messages = returning.messages();
            messages.any(|queued| queued.run.as_ref() == Some(run))
        };
        let cut = cut.into_iter().filter(|run| !is_unread(run));
        self.runs_to_go_on.extend(cut);
    }

    pub(super) async fn end_runs_left_behind(&mut self) {
        let goes_on = self.news.as_ref().is_some_and(|news| !news.news.idle);
        if !goes_on {
            let runs = std::mem::take(&mut self.runs_to_go_on);
            self.sessions.end_runs(runs, RunEnd::CUT_OFF).await;
        }
    }

    pub(super) fn runs_with(&mut self, queued: &Queued) -> RunsWith {
        if queued.asks_to_go_on() {
            RunsWith::ToGoOn(std::mem::take(&mut self.runs_to_go_on))
        } else {
            RunsWith::Own(queued.run.clone())
        }
    }

    pub(super) async fn runs_dropped(
        &mut self,
        runs: RunsWith,
        reason: Option<&str>,
        by_agent: bool,
    ) {
        let (runs, by_agents_choice) = match runs {
            RunsWith::Own(run) => (run.into_iter().collect(), RunEnd::not_taken(reason)),
            RunsWith::ToGoOn(runs) => (runs, RunEnd::CUT_OFF),
        };
        let end = if by_agent {
            by_agents_choice
        } else {
            RunEnd::STOPPED
        };
        self.sessions.end_runs(runs, end).await;
    }

    pub(super) async fn run_deferred(&mut self, queued: &mut Queued) {
        if !self.stopping {
            return;
        }
        let runs = self.runs_with(queued);
        queued.run = None;
        self.runs_dropped(runs, None, false).await;
    }

    pub(super) async fn run_not_given(
        &mut self,
        run: Option<String>,
        asks_to_go_on: bool,
        e: SessionError,
    ) {
        match e {
            SessionError::ShuttingDown => {}
            SessionError::SessionEnded => self.runs.extend(run),
            _ if asks_to_go_on => {
                let runs = std::mem::take(&mut self.runs_to_go_on);
                self.sessions.end_runs(runs, RunEnd::CUT_OFF).await;
            }
            e => {
                let end = RunEnd::failed(Some(e.to_string()));
                self.sessions.end_runs(run, end).await;
            }
        }
    }

    pub(super) async fn stop_waiting_runs(&mut self) {
        let deferred = self.deferred.iter_mut();
        let mut runs: Vec<String> = deferred.filter_map(|queued| queued.run.take()).collect();
        if self.sessions.live().stopping_of(&self.id).is_asked() {
            runs.append(&mut self.runs_to_go_on);
        }
        self.sessions.end_runs(runs, RunEnd::STOPPED).await;
    }

    pub(super) fn all_runs(&mut self) -> Vec<String> {
        let mut runs = std::mem::take(&mut self.runs);
        runs.append(&mut self.runs_to_go_on);
        let waiting = self.waiting().into_iter();
        runs.extend(waiting.filter_map(|queued| queued.run.clone()));
        runs
    }

    pub(super) async fn end_all_runs(&mut self, runs: Vec<String>, exit_reason: Option<&str>) {
        let end = match self.ended_by {
            EndedBy::User => RunEnd::STOPPED,
            EndedBy::Agent => RunEnd::failed(exit_reason.map(str::to_string)),
        };
        self.sessions.end_runs(runs, end).await;
    }
}
