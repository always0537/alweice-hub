use crate::live::Seen;
use crate::session::{SessionState, WaitsFor};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Progress {
    Working,
    WaitsForUser,
    Quiet,
}

impl Seen {
    fn progress(&self) -> Progress {
        let session = &self.session;
        if session.report.is_some_and(|report| report.read < report.no) {
            return Progress::Working;
        }
        if session.state == SessionState::Ended || self.is_told_to_stop {
            return Progress::Quiet;
        }
        let asks = |of: WaitsFor| {
            let mut open = session.asks.iter().filter(|ask| ask.outcome.is_none());
            open.any(|ask| ask.to == of)
        };
        if asks(WaitsFor::Lead) {
            return Progress::Working;
        }
        let waits_alone = session.lead.is_none() && session.state == SessionState::Waiting;
        if asks(WaitsFor::User) || waits_alone {
            return Progress::WaitsForUser;
        }
        match session.turn_running || self.is_new || self.is_about_to_run {
            true => Progress::Working,
            false => Progress::Quiet,
        }
    }

    pub fn is_still_working(&self) -> bool {
        self.progress() == Progress::Working
    }

    pub fn waits_for_user(&self) -> bool {
        self.progress() == Progress::WaitsForUser
    }
}
