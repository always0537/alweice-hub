use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use hub_agent_base::session::ReportState;
use tokio::sync::watch;

use crate::act::{self, ActError, MailState, MailStatus, TeamMail};
use crate::acting::{Acting, Place};
use crate::changes::{TeamChanges, report_mail};
use crate::live::LiveSessions;
use crate::open::RESEND_AFTER;
use crate::session::SessionState;

#[cfg(test)]
mod tests;

const STARTED_ELSEWHERE: &str = "STARTED_ELSEWHERE";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    ToHand,
    Handed,
    WaitsForATurn,
    Read,
}

impl Stage {
    fn after(state: MailState) -> Stage {
        match state {
            MailState::Read | MailState::Over { .. } => Stage::Read,
            MailState::Dropped => Stage::WaitsForATurn,
            MailState::Waiting | MailState::Kept { .. } => Stage::Handed,
        }
    }
}

struct Hand {
    lead: Place,
    worker: Place,
    no: i64,
    stage: Stage,
    leads_list: Option<u64>,
    is_busy: bool,
    is_called: bool,
}

impl Hand {
    fn new(lead: &Place, worker: &Place) -> Hand {
        Hand {
            lead: lead.clone(),
            worker: worker.clone(),
            no: 0,
            stage: Stage::ToHand,
            leads_list: None,
            is_busy: false,
            is_called: false,
        }
    }

    fn has_nothing_to_do(&self, live: &LiveSessions) -> bool {
        let last = live.get(&self.worker).and_then(|seen| seen.session.report);
        last.is_some_and(|report| report.no == self.no)
            && match self.stage {
                Stage::ToHand | Stage::Read => false,
                Stage::Handed => self.leads_list == live.last_read(&self.lead.machine),
                Stage::WaitsForATurn => true,
            }
    }
}

enum Next {
    Done,
    GoOn,
    TryAgain,
}

struct Desk {
    changes: Arc<TeamChanges>,
    closing: watch::Receiver<bool>,
    hands: Mutex<HashMap<String, Hand>>,
}

#[derive(Clone)]
pub(crate) struct Reports(Arc<Desk>);

fn state_of(report: &act::Report) -> Option<ReportState> {
    match report.state.as_deref()? {
        "done" => Some(ReportState::Done),
        "failed" => Some(ReportState::Failed),
        "stopped" => Some(ReportState::Stopped),
        "ended" => Some(ReportState::Ended),
        _ => None,
    }
}

fn is_unread(live: &LiveSessions, lead: &Place, worker: &Place) -> bool {
    live.get(worker).is_some_and(|seen| {
        let last = seen.session.report;
        seen.session.led_by() == Some(&*lead.session)
            && !live.is_being_opened(lead, worker)
            && last.is_some_and(|report| report.read < report.no)
    })
}

fn id_of(worker: &str, no: i64) -> String {
    format!("{worker}:{no}:report")
}

fn read_id(id: &str) -> Option<(&str, i64)> {
    let (worker, no) = id.strip_suffix(":report")?.rsplit_once(':')?;
    Some((worker, no.parse().ok()?))
}

impl Reports {
    pub(crate) fn new(changes: Arc<TeamChanges>, closing: watch::Receiver<bool>) -> Reports {
        Reports(Arc::new(Desk {
            changes,
            closing,
            hands: Mutex::default(),
        }))
    }

    fn live(&self) -> &Arc<LiveSessions> {
        &self.0.changes.live
    }

    fn acting(&self) -> &Acting {
        &self.0.changes.acting
    }

    fn runs_team_of(&self, lead: &Place) -> bool {
        let lead = self.live().get(lead);
        lead.is_none_or(|lead| self.0.changes.why_not_its_team(&lead).is_none())
    }

    fn is_due(&self, lead: &Place, worker: &Place) -> bool {
        self.runs_team_of(lead) && is_unread(self.live(), lead, worker)
    }

    fn hands(&self) -> MutexGuard<'_, HashMap<String, Hand>> {
        self.0.hands.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn until_closing(&self, work: impl Future<Output = ()> + Send + 'static) {
        let mut closing = self.0.closing.clone();
        tokio::spawn(async move {
            tokio::select! {
                () = work => {}
                _ = closing.wait_for(|closing| *closing) => {}
            }
        });
    }

    fn call(&self, lead: &Place, worker: &Place) {
        let mut hands = self.hands();
        let hand = hands.entry(worker.session.clone());
        let hand = hand.or_insert_with(|| Hand::new(lead, worker));
        if hand.lead != *lead || hand.worker != *worker {
            hand.lead = lead.clone();
            hand.worker = worker.clone();
            hand.stage = Stage::ToHand;
        }
        hand.is_called = true;
        if !hand.is_busy && !hand.has_nothing_to_do(self.live()) {
            hand.is_busy = true;
            let (this, id) = (self.clone(), worker.session.clone());
            self.until_closing(async move { this.work(&id).await });
        }
    }

    async fn work(&self, id: &str) {
        loop {
            let (lead, worker, no, stage) = {
                let mut hands = self.hands();
                let Some(hand) = hands.get_mut(id) else {
                    return;
                };
                hand.is_called = false;
                let (lead, worker) = (hand.lead.clone(), hand.worker.clone());
                (lead, worker, hand.no, hand.stage)
            };
            let next = match stage {
                Stage::Read => self.mark(&lead, &worker, no).await,
                _ => self.hand(&lead, &worker).await,
            };
            match next {
                Next::GoOn => {}
                Next::TryAgain => tokio::time::sleep(RESEND_AFTER).await,
                Next::Done => {
                    let mut hands = self.hands();
                    let Some(hand) = hands.get_mut(id) else {
                        return;
                    };
                    if !self.is_due(&hand.lead, &hand.worker) {
                        hands.remove(id);
                        return;
                    }
                    if !hand.is_called || hand.has_nothing_to_do(self.live()) {
                        hand.is_busy = false;
                        return;
                    }
                }
            }
        }
    }

    async fn mark(&self, lead: &Place, worker: &Place, no: i64) -> Next {
        if !self.runs_team_of(lead) {
            return Next::Done;
        }
        match self.acting().read(worker, no).await {
            Ok(()) => {
                self.move_on(worker, no, Stage::ToHand);
                Next::GoOn
            }
            Err(why) => self.failed(lead, worker, no, "mark a report as read", &why),
        }
    }

    async fn hand(&self, lead: &Place, worker: &Place) -> Next {
        let live = self.live();
        if !self.is_due(lead, worker) {
            return Next::Done;
        }
        let (Some(to), Some(about)) = (live.get(lead), live.get(worker)) else {
            return Next::Done;
        };
        let last_no = about.session.report.map_or(0, |report| report.no);
        let report = match self.acting().report(worker).await {
            Ok(report) => report,
            Err(why) => return self.failed(lead, worker, last_no, "read a report", &why),
        };
        let Some(state) = state_of(&report).filter(|_| report.read < report.no) else {
            return Next::Done;
        };
        if !self.is_due(lead, worker) {
            return Next::Done;
        }
        let no = report.no;
        self.begin(worker, no, live.last_read(&lead.machine));
        let from = self.0.changes.everyone().mail_from(&about);
        let has_ended = to.session.state == SessionState::Ended;
        let mail = TeamMail {
            id: id_of(&worker.session, no),
            mail: report_mail(state, from, Some(report)),
            wake: !has_ended && !live.is_from_before(lead, worker, no),
            start: false,
        };
        match self.acting().mail(lead, mail).await {
            Ok(status) => self.answered(lead, worker, no, status.state),
            Err(why) => self.failed(lead, worker, no, "hand a report over", &why),
        }
    }

    fn begin(&self, worker: &Place, no: i64, leads_list: Option<u64>) {
        if let Some(hand) = self.hands().get_mut(&worker.session) {
            hand.no = no;
            hand.stage = Stage::ToHand;
            hand.leads_list = leads_list;
        }
    }

    fn move_on(&self, worker: &Place, no: i64, stage: Stage) {
        if let Some(hand) = self.hands().get_mut(&worker.session)
            && hand.no == no
        {
            hand.stage = stage;
        }
    }

    fn answered(&self, lead: &Place, worker: &Place, no: i64, state: MailState) -> Next {
        let stage = {
            let mut hands = self.hands();
            let hand = hands.get_mut(&worker.session);
            let Some(hand) = hand.filter(|hand| hand.no == no) else {
                return Next::Done;
            };
            let stage = Stage::after(state);
            let has_moved_since = hand.stage != Stage::ToHand;
            if has_moved_since && stage != Stage::Read {
                hand.stage
            } else {
                hand.stage = stage;
                if stage == Stage::WaitsForATurn {
                    self.wait_for_a_turn(lead, worker, no);
                }
                stage
            }
        };
        match stage {
            Stage::Read => Next::GoOn,
            _ => Next::Done,
        }
    }

    fn failed(&self, lead: &Place, worker: &Place, no: i64, doing: &str, why: &ActError) -> Next {
        match why {
            ActError::Unknown => Next::TryAgain,
            ActError::Offline { .. } => Next::Done,
            ActError::Refused { code, .. } if code == STARTED_ELSEWHERE => {
                self.move_on(worker, no, Stage::ToHand);
                Next::Done
            }
            ActError::Refused { code, message } => {
                self.0.changes.log.error(&format!(
                    "Couldn't {doing} of worker {}: {code}: {message}",
                    worker.session
                ));
                if let Some(hand) = self.hands().get_mut(&worker.session) {
                    hand.no = no;
                    hand.stage = Stage::WaitsForATurn;
                }
                self.wait_for_a_turn(lead, worker, no);
                Next::Done
            }
        }
    }

    fn wait_for_a_turn(&self, lead: &Place, worker: &Place, no: i64) {
        let (this, lead, worker) = (self.clone(), lead.clone(), worker.clone());
        let before = self.live().turns_over(&lead);
        self.until_closing(async move {
            let live = this.live().clone();
            live.wait_until(|live| live.turns_over(&lead) != before)
                .await;
            let waits = {
                let mut hands = this.hands();
                let hand = hands.get_mut(&worker.session);
                let hand = hand.filter(|hand| hand.no == no && hand.stage == Stage::WaitsForATurn);
                hand.map(|hand| hand.stage = Stage::ToHand).is_some()
            };
            if waits {
                this.call(&lead, &worker);
            }
        });
    }

    pub(crate) fn result_unread(&self, lead: &Place, worker: &Place) {
        self.call(lead, worker);
    }

    pub(crate) fn mail_moved(&self, lead: &Place, status: &MailStatus) {
        let Some((worker, no)) = read_id(&status.id) else {
            return;
        };
        let stage = Stage::after(status.state);
        let worker = {
            let mut hands = self.hands();
            let Some(hand) = hands.get_mut(worker) else {
                return;
            };
            if hand.no != no || hand.lead != *lead || hand.stage == stage {
                return;
            }
            hand.stage = stage;
            hand.worker.clone()
        };
        match stage {
            Stage::Read => self.call(lead, &worker),
            Stage::WaitsForATurn => self.wait_for_a_turn(lead, &worker, no),
            Stage::ToHand | Stage::Handed => {}
        }
    }
}
