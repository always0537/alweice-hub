use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use hub_agent_base::session::{ReportState, Request};
use serde::Deserialize;
use tokio::sync::watch;

use crate::act::{ActError, MailStatus, Report};
use crate::acting::Place;
use crate::changes::{TeamChanges, report_mail};
use crate::handing::Handing;
use crate::live::LiveSessions;
use crate::open::RESEND_AFTER;
use crate::session::{Ask, HandedBy, SessionState, WaitsFor};

mod table;

use table::{Do, Handed, Letter, what_to_do};

#[cfg(test)]
pub(crate) mod tests;

const ALREADY_ANSWERED: &str = "ALREADY_ANSWERED";

#[derive(Debug, Clone, Default)]
struct Known {
    asks: Handed,
    reminder: Handed,
    moves: u64,
    is_decided: bool,
}

impl Known {
    fn set(&mut self, letter: Letter, handed: Handed) {
        match letter {
            Letter::Asks => self.asks = handed,
            Letter::Reminder => self.reminder = handed,
        }
    }

    fn ask_again_where_it_is(&mut self) {
        for handed in [&mut self.asks, &mut self.reminder] {
            if let Handed::At(state) = handed
                && !state.is_last()
            {
                *handed = Handed::NotYet;
            }
        }
    }
}

struct Case {
    lead: Place,
    worker: Place,
    no: i64,
    run: String,
    request_id: String,
    request: Option<Request>,
    known: watch::Sender<Known>,
}

impl Case {
    fn new(live: &LiveSessions, lead: &Place, worker: &Place, ask: &Ask) -> Case {
        let report = live.get(worker).and_then(|seen| seen.session.report);
        Case {
            lead: lead.clone(),
            worker: worker.clone(),
            no: report.map_or(0, |report| report.no),
            run: live.run_of(&worker.machine),
            request_id: ask.request_id.clone(),
            request: Request::deserialize(&ask.request).ok(),
            known: watch::Sender::default(),
        }
    }

    fn id_of(&self, letter: Letter) -> String {
        let kind = match letter {
            Letter::Asks => "asks",
            Letter::Reminder => "reminder",
        };
        let (worker, no, request) = (&self.worker.session, self.no, &self.request_id);
        format!("{worker}:{no}:{kind}:{request}")
    }

    fn look(&self, live: &LiveSessions) -> Look {
        Look {
            stands: self.stands(live),
            leads_machine_lost: live.times_lost(&self.lead.machine),
            is_lead_read: live.is_whole(&self.lead.machine),
            lead_has_ended: live
                .get(&self.lead)
                .is_none_or(|lead| lead.session.state == SessionState::Ended),
        }
    }

    fn stands(&self, live: &LiveSessions) -> Stands {
        let Some(worker) = live.get(&self.worker) else {
            return Stands::Over;
        };
        if worker.session.led_by() != Some(&*self.lead.session) {
            return Stands::Over;
        }
        if !live.is_online(&self.worker.machine) || !live.is_whole(&self.worker.machine) {
            return Stands::OutOfSight;
        }
        if live.run_of(&self.worker.machine) != self.run {
            return Stands::Over;
        }
        let mut asks = worker.session.asks.iter();
        let ask = asks.find(|ask| ask.request_id == self.request_id && ask.outcome.is_none());
        ask.map_or(Stands::Over, |ask| Stands::WaitsFor(ask.to))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stands {
    WaitsFor(WaitsFor),
    OutOfSight,
    Over,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Look {
    stands: Stands,
    leads_machine_lost: u64,
    is_lead_read: bool,
    lead_has_ended: bool,
}

type Key = (Place, String);

struct Desk {
    handing: Handing,
    cases: Mutex<HashMap<Key, Arc<Case>>>,
}

#[derive(Clone)]
pub(crate) struct Decisions(Arc<Desk>);

impl Decisions {
    pub(crate) fn new(changes: Arc<TeamChanges>, closing: watch::Receiver<bool>) -> Decisions {
        Decisions(Arc::new(Desk {
            handing: Handing::new(changes, closing),
            cases: Mutex::default(),
        }))
    }

    fn changes(&self) -> &TeamChanges {
        &self.0.handing.changes
    }

    fn live(&self) -> &LiveSessions {
        &self.changes().live
    }

    fn cases(&self) -> MutexGuard<'_, HashMap<Key, Arc<Case>>> {
        self.0.cases.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn asks_the_lead(&self, lead: &Place, worker: &Place, asks: &[Ask]) {
        if self.live().is_being_opened(lead, worker) {
            return;
        }
        for ask in asks {
            let key = (worker.clone(), ask.request_id.clone());
            let mut cases = self.cases();
            if cases.contains_key(&key) {
                continue;
            }
            let case = Arc::new(Case::new(self.live(), lead, worker, ask));
            cases.insert(key.clone(), case.clone());
            let this = self.clone();
            self.0.handing.until_closing(async move {
                this.follow(&case).await;
                this.cases().remove(&key);
                this.live().look_again();
            });
        }
    }

    pub(crate) fn mail_moved(&self, lead: &Place, status: &MailStatus) {
        for case in self.cases().values().filter(|case| case.lead == *lead) {
            for letter in [Letter::Asks, Letter::Reminder] {
                if case.id_of(letter) == status.id {
                    case.known.send_modify(|known| {
                        known.set(letter, Handed::At(status.state));
                        known.moves += 1;
                    });
                }
            }
        }
    }

    pub(crate) fn lead_decided(&self, worker: &Place, request: &str) {
        let key = (worker.clone(), request.to_string());
        if let Some(case) = self.cases().get(&key) {
            case.known.send_modify(|known| known.is_decided = true);
        }
    }

    async fn follow(&self, case: &Case) {
        let mut changes = case.known.subscribe();
        let mut lost = self.live().times_lost(&case.lead.machine);
        let mut was_with_the_user = false;
        loop {
            let look = case.look(self.live());
            if look.is_lead_read && look.leads_machine_lost != lost {
                lost = look.leads_machine_lost;
                case.known.send_modify(Known::ask_again_where_it_is);
            }
            let known = changes.borrow_and_update().clone();
            let next = match look.stands {
                Stands::Over => return,
                Stands::WaitsFor(WaitsFor::Lead) if was_with_the_user => return,
                Stands::WaitsFor(WaitsFor::Lead) if !known.is_decided => {
                    what_to_do(known.asks, known.reminder, look.lead_has_ended)
                }
                Stands::WaitsFor(WaitsFor::User) => {
                    was_with_the_user = true;
                    Do::Wait
                }
                Stands::WaitsFor(WaitsFor::Lead) | Stands::OutOfSight => Do::Wait,
            };
            match next {
                Do::Hand(letter) => self.hand(case, letter).await,
                Do::AskUser => self.ask_user(case).await,
                Do::Wait => {
                    tokio::select! {
                        _ = changes.changed() => {}
                        () = self.live().wait_until(|live| case.look(live) != look) => {}
                    }
                }
            }
        }
    }

    async fn hand(&self, case: &Case, letter: Letter) {
        let set = |handed| case.known.send_modify(|known| known.set(letter, handed));
        let (Some(request), Some(about)) = (&case.request, self.live().get(&case.worker)) else {
            return set(Handed::NotTaken);
        };
        let report = match self.changes().acting.report(&case.worker).await {
            Ok(report) => Some(report),
            Err(ActError::Refused { .. }) => None,
            Err(ActError::Offline { .. } | ActError::Unknown) => {
                return tokio::time::sleep(RESEND_AFTER).await;
            }
        };
        if case.stands(self.live()) != Stands::WaitsFor(WaitsFor::Lead) {
            return;
        }
        let last = report.map(|report| Report {
            reason: None,
            ..report
        });
        let request = Box::new(request.clone());
        let state = match letter {
            Letter::Asks => ReportState::Asks { request },
            Letter::Reminder => ReportState::Reminder { request },
        };
        let from = self.changes().everyone().mail_from(&about);
        let mail = report_mail(state, from, last);
        let moves = case.known.borrow().moves;
        let id = case.id_of(letter);
        match self.0.handing.hand(&case.lead, id, mail, true).await {
            Ok(status) => case.known.send_modify(|known| {
                if known.moves == moves {
                    known.set(letter, Handed::At(status.state));
                }
            }),
            Err(ActError::Unknown) => tokio::time::sleep(RESEND_AFTER).await,
            Err(ActError::Offline { .. }) => set(Handed::NotTaken),
            Err(ActError::Refused { code, message }) => {
                self.log_refused("hand over a request", case, &code, &message);
                set(Handed::NotTaken);
            }
        }
    }

    async fn ask_user(&self, case: &Case) {
        let acting = &self.changes().acting;
        let asked = acting.ask_user(&case.worker, &case.request_id, HandedBy::Hub, None);
        match asked.await {
            Ok(()) => {}
            Err(ActError::Offline { .. } | ActError::Unknown) => {
                return tokio::time::sleep(RESEND_AFTER).await;
            }
            Err(ActError::Refused { code, .. }) if code == ALREADY_ANSWERED => {}
            Err(ActError::Refused { code, message }) => {
                self.log_refused("hand the user a request", case, &code, &message);
            }
        }
        case.known.send_modify(|known| known.is_decided = true);
    }

    fn log_refused(&self, doing: &str, case: &Case, code: &str, message: &str) {
        let handing = &self.0.handing;
        handing.log_refused(doing, &case.worker, code, message);
    }
}
