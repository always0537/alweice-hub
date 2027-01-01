use hub_agent_base::session::TurnEnd;

use super::{Actor, Queued};
use crate::sessions::live::EndedBy;
use crate::sessions::runs::RunEnd;

impl Actor {
    pub(super) async fn run_read(&mut self, queued: &Queued) {
        if let Some(run) = &queued.run
            && !self.runs.contains(run)
        {
            self.runs.push(run.clone());
            self.sessions.note_run_read(run).await;
        }
    }

    pub(super) async fn runs_turn_over(&mut self, end: &TurnEnd) {
        if self.ending && *end != TurnEnd::Done {
            return;
        }
        let end = match end {
            TurnEnd::Done => RunEnd::DONE,
            TurnEnd::Error { message } => RunEnd::failed(Some(message.clone())),
            TurnEnd::Interrupted => RunEnd::STOPPED,
        };
        let runs = std::mem::take(&mut self.runs);
        self.sessions.end_runs(runs, end).await;
    }

    pub(super) async fn run_dropped(
        &mut self,
        run: Option<String>,
        reason: Option<&str>,
        by_agent: bool,
    ) {
        let end = if by_agent {
            RunEnd::not_taken(reason)
        } else {
            RunEnd::STOPPED
        };
        self.sessions.end_runs(run, end).await;
    }

    pub(super) async fn run_deferred(&mut self, queued: &mut Queued) {
        if self.stopping {
            self.sessions
                .end_runs(queued.run.take(), RunEnd::STOPPED)
                .await;
        }
    }

    pub(super) async fn stop_deferred_runs(&mut self) {
        let runs: Vec<String> = self
            .deferred
            .iter_mut()
            .filter_map(|queued| queued.run.take())
            .collect();
        self.sessions.end_runs(runs, RunEnd::STOPPED).await;
    }

    pub(super) fn all_runs(&mut self) -> Vec<String> {
        let mut runs = std::mem::take(&mut self.runs);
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
