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
    Over,
}

impl Team {
    pub(super) fn progress(&self, has_done_its_work: bool) -> Progress {
        let lead_waits = self.lead.as_ref().is_some_and(Seen::waits_for_user);
        let hears_of_workers = !self.workers.is_empty() && self.lead_still_works();
        let lead_goes_on = self.lead.as_ref().is_some_and(goes_on_later);
        let lead_works = !lead_waits && (!has_done_its_work || hears_of_workers || lead_goes_on);
        let workers = self.workers_with_reports_to_be_read();
        if lead_works || self.opens_another || workers.iter().any(has_more_to_do) {
            Progress::Working
        } else if lead_waits || workers.iter().any(Seen::waits_for_user) {
            Progress::WaitsForUser
        } else {
            Progress::Over
        }
    }

    pub(super) fn comes_back(&self) -> bool {
        let mut open = self
            .lead
            .iter()
            .chain(&self.workers)
            .filter(|seen| is_open(seen));
        open.any(|seen| seen.session.returning || seen.session.held_by_quota)
    }

    pub(super) fn has_stopped_for_now(&self) -> bool {
        let mut all = self.lead.iter().chain(&self.workers);
        all.any(goes_on_later)
    }

    fn workers_with_reports_to_be_read(&self) -> Vec<Seen> {
        let mut workers = self.workers.clone();
        if !self.lead.as_ref().is_some_and(is_open) {
            for worker in &mut workers {
                worker.session.report = None;
            }
        }
        workers
    }

    pub(super) fn lead_still_works(&self) -> bool {
        self.lead.as_ref().is_some_and(Seen::is_still_working)
    }

    pub(super) fn may_be_ended(&self) -> bool {
        let mut all = self.lead.iter().chain(&self.workers);
        !self.lead_still_works() && all.all(|seen| !is_open(seen) || has_no_background(seen))
    }

    pub(super) fn open_workers(&self) -> impl Iterator<Item = &Seen> {
        self.workers.iter().filter(|worker| is_open(worker))
    }

    pub(super) fn lead_has_ended(&self) -> bool {
        self.lead.as_ref().is_some_and(|lead| !is_open(lead))
    }
}

fn goes_on_later(seen: &Seen) -> bool {
    is_open(seen) && seen.session.goes_on_later
}

fn has_more_to_do(seen: &Seen) -> bool {
    seen.is_still_working() || (goes_on_later(seen) && !seen.waits_for_user())
}

pub(super) fn is_open(seen: &Seen) -> bool {
    seen.session.state != SessionState::Ended
}

fn has_no_background(seen: &Seen) -> bool {
    seen.session.background == 0 && seen.session.timers == 0
}
