use hub_teams::live::Seen;
use hub_teams::session::SessionState;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Team {
    pub lead: Option<Seen>,
    pub workers: Vec<Seen>,
    pub opens_another: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Progress {
    Working,
    WaitsForUser,
    OnlyUnread,
    Quiet,
}

impl Team {
    pub(super) fn progress(&self, has_done_its_work: bool) -> Progress {
        let open = self.open_sessions();
        let lead_waits = self.lead.as_ref().is_some_and(Seen::waits_for_user);
        let has_work_left = !has_done_its_work && !lead_waits;
        if has_work_left || self.opens_another || open.iter().any(has_more_to_do) {
            Progress::Working
        } else if open.iter().any(Seen::waits_for_user) {
            Progress::WaitsForUser
        } else if self.has_unread_reports() {
            Progress::OnlyUnread
        } else {
            Progress::Quiet
        }
    }

    fn open_sessions(&self) -> Vec<Seen> {
        let lead = self.lead.clone().filter(is_open);
        let mut workers: Vec<Seen> = self.open_workers().cloned().collect();
        for worker in &mut workers {
            worker.session.report = None;
        }
        lead.into_iter().chain(workers).collect()
    }

    fn has_unread_reports(&self) -> bool {
        let may_be_heard_of = |worker: &&Seen| is_open(worker) || worker.is_online;
        let workers = self.workers.iter().filter(may_be_heard_of);
        let mut reports = workers.filter_map(|worker| worker.session.report);
        self.lead.as_ref().is_some_and(is_open) && reports.any(|report| report.read < report.no)
    }

    pub(super) fn has_workers(&self) -> bool {
        self.opens_another || !self.workers.is_empty()
    }

    pub(super) fn has_background(&self) -> bool {
        let mut open = self.open_sessions().into_iter();
        open.any(|seen| seen.session.background > 0 || seen.session.timers > 0)
    }

    pub(super) fn open_workers(&self) -> impl Iterator<Item = &Seen> {
        self.workers.iter().filter(|worker| is_open(worker))
    }

    pub(super) fn lead_has_ended(&self) -> bool {
        self.lead.as_ref().is_some_and(|lead| !is_open(lead))
    }
}

fn has_more_to_do(seen: &Seen) -> bool {
    let session = &seen.session;
    let goes_on_later = session.goes_on_later && !seen.waits_for_user();
    seen.is_still_working() || session.returning || session.held_by_quota || goes_on_later
}

pub(super) fn is_open(seen: &Seen) -> bool {
    seen.session.state != SessionState::Ended
}
