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
        let lead_works = !lead_waits && (!has_done_its_work || hears_of_workers);
        let workers = self.workers_with_reports_to_be_read();
        if lead_works || self.opens_another || workers.iter().any(Seen::is_still_working) {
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

    pub(super) fn is_to_stop_for(&self, is_updating: impl Fn(&str) -> bool) -> bool {
        let mut open = self
            .lead
            .iter()
            .chain(&self.workers)
            .filter(|seen| is_open(seen));
        !self.workers.is_empty() && open.any(|seen| is_updating(&seen.place.machine))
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

fn is_open(seen: &Seen) -> bool {
    seen.session.state != SessionState::Ended
}

fn has_no_background(seen: &Seen) -> bool {
    seen.session.background == 0 && seen.session.timers == 0
}
