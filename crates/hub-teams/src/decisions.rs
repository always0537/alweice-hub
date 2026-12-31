use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use hub_agent_base::session::{MailFrom, ReportState, Request};
use serde::Deserialize;
use serde_json::Value;
use tokio::sync::watch;

use crate::act::{ActError, MailState, MailStatus, Report, RequestClosed};
use crate::acting::Place;
use crate::changes::{TeamChanges, report_mail};
use crate::handing::{Handing, is_not_ours_yet};
use crate::live::{LiveSessions, Seen};
use crate::open::RESEND_AFTER;
use crate::session::{Ask, HandedBy, SessionState, WaitsFor};

mod outcome;
mod table;

use outcome::Outcome;
use table::{Do, Handed, Letter, what_to_do};

#[cfg(test)]
pub(crate) mod tests;

const ALREADY_ANSWERED: &str = "ALREADY_ANSWERED";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Decision {
    #[default]
    Open,
    Answered,
    PassedOn(HandedBy),
    GivenUp,
}

#[derive(Debug, Clone)]
struct Closed(Option<Outcome>);

#[derive(Debug, Clone, Default)]
struct Known {
    asks: Handed,
    reminder: Handed,
    has_reached_the_lead: bool,
    moves: u64,
    decision: Decision,
    closed: Option<Closed>,
}

impl Known {
    fn set(&mut self, letter: Letter, handed: Handed) {
        if let (Letter::Asks, Handed::At(state)) = (letter, handed) {
            self.has_reached_the_lead = !matches!(state, MailState::Kept { .. });
        }
        match letter {
            Letter::Asks => self.asks = handed,
            Letter::Reminder => self.reminder = handed,
        }
    }

    fn handed_by(&self) -> Option<HandedBy> {
        match self.decision {
            Decision::PassedOn(by) => Some(by),
            Decision::Open | Decision::Answered | Decision::GivenUp => None,
        }
    }

    fn missed(&self, kept: Option<&Value>) -> Option<Outcome> {
        match kept {
            _ if self.decision == Decision::Answered => None,
            Some(outcome) => Outcome::kept(outcome),
            None => self.has_reached_the_lead.then_some(Outcome::NOT_KNOWN),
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
    from: MailFrom,
    no: i64,
    run: String,
    request_id: String,
    request: Option<Request>,
    known: watch::Sender<Known>,
}

impl Case {
    fn id_of(&self, letter: Letter) -> String {
        self.id(match letter {
            Letter::Asks => "asks",
            Letter::Reminder => "reminder",
        })
    }

    fn id(&self, kind: &str) -> String {
        let (worker, no, request) = (&self.worker.session, self.no, &self.request_id);
        format!("{worker}:{no}:{kind}:{request}")
    }

    fn look(&self, handing: &Handing) -> Look {
        let live = &handing.changes.live;
        Look {
            stands: self.stands(handing),
            leads_machine_lost: live.times_lost(&self.lead.machine),
            workers_machine_lost: live.times_lost(&self.worker.machine),
            is_lead_read: live.is_whole(&self.lead.machine),
            lead_has_ended: live
                .get(&self.lead)
                .is_none_or(|lead| lead.session.state == SessionState::Ended),
        }
    }

    fn stands(&self, handing: &Handing) -> Stands {
        let live = &handing.changes.live;
        if !handing.runs_team_of(&self.lead) {
            return Stands::Left;
        }
        let Some(worker) = live.get(&self.worker) else {
            return Stands::Left;
        };
        if worker.session.led_by() != Some(&*self.lead.session) {
            return Stands::Left;
        }
        if !live.is_online(&self.worker.machine) || !live.is_whole(&self.worker.machine) {
            return Stands::OutOfSight;
        }
        if live.run_of(&self.worker.machine) != self.run {
            return Stands::Over(None);
        }
        match worker.session.ask(&self.request_id) {
            Some(ask) if ask.outcome.is_none() => Stands::WaitsFor(ask.to),
            ask => Stands::Over(ask.and_then(|ask| ask.outcome.clone())),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Stands {
    WaitsFor(WaitsFor),
    OutOfSight,
    Over(Option<Value>),
    Left,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Look {
    stands: Stands,
    leads_machine_lost: u64,
    workers_machine_lost: u64,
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
            let Some(seen) = self.live().get(worker) else {
                return;
            };
            let case = self.case(lead, &seen, ask, Known::default());
            self.begin(&mut cases, case);
        }
    }

    fn case(&self, lead: &Place, worker: &Seen, ask: &Ask, known: Known) -> Case {
        let place = &worker.place;
        Case {
            lead: lead.clone(),
            worker: place.clone(),
            from: self.changes().everyone().mail_from(worker),
            no: worker.session.report.map_or(0, |report| report.no),
            run: self.live().run_of(&place.machine),
            request_id: ask.request_id.clone(),
            request: Request::deserialize(&ask.request).ok(),
            known: watch::Sender::new(known),
        }
    }

    fn begin(&self, cases: &mut HashMap<Key, Arc<Case>>, case: Case) {
        let key = (case.worker.clone(), case.request_id.clone());
        let case = Arc::new(case);
        cases.insert(key.clone(), case.clone());
        let this = self.clone();
        self.0.handing.until_closing(async move {
            this.follow(&case).await;
            this.cases().remove(&key);
            this.live().look_again();
        });
    }

    pub(crate) fn request_closed(&self, worker: &Place, closed: &RequestClosed, is_new: bool) {
        let Some(seen) = self.live().get(worker) else {
            return;
        };
        let ask = seen.session.ask(&closed.request_id);
        if ask.is_some_and(|ask| ask.user_only) {
            return;
        }
        let key = (worker.clone(), closed.request_id.clone());
        let mut cases = self.cases();
        if let Some(case) = cases.get(&key) {
            case.known.send_modify(|known| {
                let by = ask.and_then(|ask| ask.by).or(known.handed_by());
                known.closed = Some(Closed(Outcome::heard(closed, by)));
            });
        } else if let (Some(ask), Some(lead)) = (ask, self.own_lead_of(&seen))
            && is_new
            && !self.live().is_being_opened(&lead, worker)
        {
            let known = Known {
                closed: Some(Closed(Outcome::heard(closed, ask.by))),
                ..Known::default()
            };
            let case = self.case(&lead, &seen, ask, known);
            self.begin(&mut cases, case);
        }
    }

    fn own_lead_of(&self, worker: &Seen) -> Option<Place> {
        let mut all = self.live().all().into_iter();
        let lead = all.find(|seen| Some(&*seen.session.id) == worker.session.led_by())?;
        let team = lead.session.team?;
        (team.hub == self.changes().own.id).then_some(lead.place)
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

    pub(crate) fn lead_answered(&self, worker: &Place, request: &str) {
        self.decided(worker, request, Decision::Answered);
    }

    pub(crate) fn lead_passed_on(&self, worker: &Place, request: &str) {
        self.decided(worker, request, Decision::PassedOn(HandedBy::Lead));
    }

    fn decided(&self, worker: &Place, request: &str, decision: Decision) {
        let key = (worker.clone(), request.to_string());
        if let Some(case) = self.cases().get(&key) {
            case.known.send_modify(|known| known.decision = decision);
        }
    }

    async fn follow(&self, case: &Case) {
        let mut changes = case.known.subscribe();
        let mut lost = self.live().times_lost(&case.lead.machine);
        let mut worker_seen_at = self.live().times_lost(&case.worker.machine);
        let mut was_with_the_user = false;
        loop {
            let look = case.look(&self.0.handing);
            if let Stands::WaitsFor(_) = look.stands {
                worker_seen_at = look.workers_machine_lost;
            }
            if look.is_lead_read && look.leads_machine_lost != lost {
                lost = look.leads_machine_lost;
                case.known.send_modify(Known::ask_again_where_it_is);
            }
            let known = changes.borrow_and_update().clone();
            let next = match &look.stands {
                Stands::Left => return,
                _ if let Some(Closed(outcome)) = &known.closed => {
                    self.tell(case, outcome.clone());
                    return self.until_it_is_gone(case).await;
                }
                Stands::Over(kept) if worker_seen_at != look.workers_machine_lost => {
                    return self.tell(case, known.missed(kept.as_ref()));
                }
                Stands::WaitsFor(WaitsFor::Lead) if was_with_the_user => return,
                Stands::WaitsFor(WaitsFor::Lead) if known.decision == Decision::Open => {
                    what_to_do(known.asks, known.reminder, look.lead_has_ended)
                }
                Stands::WaitsFor(WaitsFor::User) => {
                    was_with_the_user = true;
                    Do::Wait
                }
                Stands::WaitsFor(WaitsFor::Lead) | Stands::OutOfSight | Stands::Over(_) => Do::Wait,
            };
            match next {
                Do::Hand(letter) => self.hand(case, letter).await,
                Do::AskUser => self.ask_user(case).await,
                Do::Wait => {
                    tokio::select! {
                        _ = changes.changed() => {}
                        () = self.live().wait_until(|_| case.look(&self.0.handing) != look) => {}
                    }
                }
            }
        }
    }

    async fn until_it_is_gone(&self, case: &Case) {
        let is_gone = |_: &LiveSessions| match case.stands(&self.0.handing) {
            Stands::WaitsFor(_) | Stands::OutOfSight => false,
            Stands::Over(_) | Stands::Left => true,
        };
        self.live().wait_until(is_gone).await;
    }

    fn tell(&self, case: &Case, outcome: Option<Outcome>) {
        let Some(outcome) = outcome else {
            return;
        };
        let about = self.live().get(&case.worker);
        let from = about.map_or_else(
            || case.from.clone(),
            |about| self.changes().everyone().mail_from(&about),
        );
        let mail = report_mail(outcome.state(&case.request_id), from, None);
        let (this, id) = (self.clone(), case.id("answered"));
        let (lead, worker) = (case.lead.clone(), case.worker.clone());
        self.0.handing.until_closing(async move {
            let handing = &this.0.handing;
            while handing.runs_team_of(&lead) {
                let owners = handing.owners(&lead, &worker);
                let mail = handing.hand(&lead, id.clone(), mail.clone(), outcome.wakes);
                match mail.await {
                    Ok(_) => return,
                    Err(why) if is_not_ours_yet(&why) => {
                        let came_over = handing.until_one_came_over(&lead, &worker, &owners);
                        came_over.await;
                        continue;
                    }
                    Err(ActError::Refused { code, message }) => {
                        let doing = "tell the outcome of a request";
                        return handing.log_refused(doing, &worker, &code, &message);
                    }
                    Err(ActError::Offline { .. } | ActError::Unknown) => {}
                }
                tokio::time::sleep(RESEND_AFTER).await;
                let live = this.live();
                live.wait_until(|live| live.is_online(&lead.machine) || live.get(&lead).is_none())
                    .await;
                if live.get(&lead).is_none() {
                    return;
                }
            }
        });
    }

    async fn hand(&self, case: &Case, letter: Letter) {
        let set = |handed| case.known.send_modify(|known| known.set(letter, handed));
        let (Some(request), Some(about)) = (&case.request, self.live().get(&case.worker)) else {
            return set(Handed::NotTaken);
        };
        let handing = &self.0.handing;
        let owners = handing.owners(&case.lead, &case.worker);
        let come_over = || handing.until_one_came_over(&case.lead, &case.worker, &owners);
        let report = match self.changes().acting.report(&case.worker).await {
            Ok(report) => Some(report),
            Err(why) if is_not_ours_yet(&why) => return come_over().await,
            Err(ActError::Refused { .. }) => None,
            Err(ActError::Offline { .. } | ActError::Unknown) => {
                return tokio::time::sleep(RESEND_AFTER).await;
            }
        };
        if case.stands(&self.0.handing) != Stands::WaitsFor(WaitsFor::Lead) {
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
        match handing.hand(&case.lead, id, mail, true).await {
            Ok(status) => case.known.send_modify(|known| {
                if known.moves == moves {
                    known.set(letter, Handed::At(status.state));
                }
            }),
            Err(ActError::Unknown) => tokio::time::sleep(RESEND_AFTER).await,
            Err(ActError::Offline { .. }) => set(Handed::NotTaken),
            Err(why) if is_not_ours_yet(&why) => come_over().await,
            Err(ActError::Refused { code, message }) => {
                self.log_refused("hand over a request", case, &code, &message);
                set(Handed::NotTaken);
            }
        }
    }

    async fn ask_user(&self, case: &Case) {
        let acting = &self.changes().acting;
        let handing = &self.0.handing;
        let owners = handing.owners(&case.lead, &case.worker);
        let asked = acting.ask_user(&case.worker, &case.request_id, HandedBy::Hub, None);
        let decision = match asked.await {
            Ok(()) => Decision::PassedOn(HandedBy::Hub),
            Err(ActError::Offline { .. } | ActError::Unknown) => {
                return tokio::time::sleep(RESEND_AFTER).await;
            }
            Err(why) if is_not_ours_yet(&why) => {
                let came_over = handing.until_one_came_over(&case.lead, &case.worker, &owners);
                return came_over.await;
            }
            Err(ActError::Refused { code, .. }) if code == ALREADY_ANSWERED => Decision::GivenUp,
            Err(ActError::Refused { code, message }) => {
                self.log_refused("hand the user a request", case, &code, &message);
                Decision::GivenUp
            }
        };
        case.known.send_modify(|known| {
            if known.decision == Decision::Open {
                known.decision = decision;
            }
        });
    }

    fn log_refused(&self, doing: &str, case: &Case, code: &str, message: &str) {
        let handing = &self.0.handing;
        handing.log_refused(doing, &case.worker, code, message);
    }
}
