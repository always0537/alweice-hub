use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use async_trait::async_trait;
use hub_base::log::Log;
use hub_machines::machines::datalink::LOCAL;
use hub_machines::push::{NoticeGate, NoticeKind, SessionNotice};

use tokio::sync::{Notify, watch};

use crate::act::ActError;
use crate::acting::{Acting, Place};
use crate::changes::write_team;
use crate::check::TEAM_TAKEN;
use crate::follow::Follower;
use crate::live::{LiveSessions, Seen, TurnEnd};
use crate::session::{SessionState, Team};
use crate::state::Inner;
use crate::turns::Turns;

#[cfg(test)]
mod tests;

pub(crate) struct TeamGate(pub Weak<Inner>);

#[async_trait]
impl NoticeGate for TeamGate {
    async fn decide(&self, notice: SessionNotice) -> Option<SessionNotice> {
        let teams = self.0.upgrade()?;
        teams.notices.decide(notice).await
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ruling {
    Send,
    Drop,
    Hold,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Standing {
    Worker { has_lead: bool },
    Lead { team_goes_on: bool, is_held: bool },
}

const ALONE: Standing = Standing::Lead {
    team_goes_on: false,
    is_held: false,
};

fn rule(notice: &SessionNotice, standing: Standing) -> Ruling {
    match (standing, notice.kind) {
        (Standing::Worker { .. }, NoticeKind::NeedsYou) => Ruling::Send,
        (Standing::Worker { has_lead }, _) => {
            let is_for_the_user = !has_lead || notice.by_user;
            if is_for_the_user && !notice.again {
                Ruling::Send
            } else {
                Ruling::Drop
            }
        }
        (Standing::Lead { team_goes_on, .. }, NoticeKind::Done) if team_goes_on => Ruling::Hold,
        (Standing::Lead { is_held, .. }, NoticeKind::Done) if notice.again && !is_held => {
            Ruling::Drop
        }
        (Standing::Lead { .. }, _) => Ruling::Send,
    }
}

fn goes_on(worker: &Seen) -> bool {
    let session = &worker.session;
    if session.report.is_some_and(|report| report.read < report.no) {
        return true;
    }
    let asks = || session.asks.iter().any(|ask| ask.outcome.is_none());
    session.state != SessionState::Ended
        && !worker.is_told_to_stop
        && (worker.is_new || worker.is_about_to_run || session.turn_running || asks())
}

fn workers_of<'a>(everyone: &'a [Seen], lead: &'a str) -> impl Iterator<Item = &'a Seen> {
    everyone
        .iter()
        .filter(move |seen| seen.session.led_by() == Some(lead))
}

fn place_of(notice: &SessionNotice) -> Place {
    let machine = notice.machine.as_deref().unwrap_or(LOCAL);
    Place::new(machine, &notice.session)
}

fn is_surely_quiet(worker: &Seen) -> bool {
    let has_ended = worker.session.state == SessionState::Ended;
    !goes_on(worker) && (has_ended || worker.was_read)
}

pub(crate) type Tell = Arc<dyn Fn(SessionNotice) + Send + Sync>;

/// Two readings of one reset may differ by a second or so.
const SAME_RESET_SECS: u64 = 60;

#[derive(Default)]
pub(crate) struct LeadNotices {
    told_limits: Vec<i64>,
    unwritten: Option<bool>,
    is_settling: bool,
    unsure_since: Option<u64>,
    judged: Option<TurnEnd>,
    is_let_go: bool,
}

impl LeadNotices {
    fn is_held(&self, lead: &Seen) -> bool {
        let team = lead.session.team.as_ref();
        self.unwritten
            .unwrap_or(lead.lost_hold.is_some() || team.is_some_and(|team| team.held))
    }

    fn is_unwritten(&self, team: &Team) -> bool {
        self.unwritten.is_some_and(|held| held != team.held)
    }

    fn is_new_limit(&mut self, until: i64) -> bool {
        let mut told = self.told_limits.iter();
        let is_new = told.all(|told| told.abs_diff(until) > SAME_RESET_SECS);
        if is_new {
            self.told_limits.push(until);
        }
        is_new
    }

    fn follow(&mut self, seen: &Seen) {
        let team = seen.session.team.as_ref();
        if seen.session.lead.is_some() {
            self.is_let_go = false;
            self.unwritten = team.is_some_and(|team| team.held).then_some(false);
        } else if team.is_some() && seen.lost_hold.is_some() {
            self.unwritten.get_or_insert(true);
        }
        let is_written = match team {
            Some(team) => !self.is_unwritten(team),
            None => self.unwritten == Some(false),
        };
        let is_sure = !self.is_settling && self.unsure_since.is_none();
        if is_written && is_sure {
            self.unwritten = None;
        }
    }

    fn let_go(&mut self) {
        self.unwritten = Some(false);
        self.is_let_go = true;
    }

    fn will_hear_of(&self, end: Option<TurnEnd>) -> bool {
        end.is_some_and(|end| end.is_told) && self.judged != end
    }

    fn rule(
        &mut self,
        notice: &SessionNotice,
        lead: &Seen,
        team_goes_on: bool,
        is_changing: bool,
    ) -> Ruling {
        if notice.kind != NoticeKind::NeedsYou {
            self.judged = lead.last_end;
        }
        let is_done = notice.kind == NoticeKind::Done;
        if is_done && notice.again && std::mem::take(&mut self.is_let_go) {
            return Ruling::Send;
        }
        let is_held = self.is_held(lead);
        let ruling = rule(
            notice,
            Standing::Lead {
                team_goes_on,
                is_held,
            },
        );
        let ruling = if is_done && ruling == Ruling::Send && is_changing {
            Ruling::Hold
        } else {
            ruling
        };
        match ruling {
            Ruling::Send => self.unwritten = Some(false),
            Ruling::Hold => self.unwritten = Some(true),
            Ruling::Drop => {}
        }
        ruling
    }
}

pub(crate) struct Notices {
    pub is_on: bool,
    pub own: String,
    pub live: Arc<LiveSessions>,
    pub follower: Follower,
    pub acting: Arc<Acting>,
    pub turns: Arc<Turns>,
    pub tell: Tell,
    pub log: Log,
    pub leads: Mutex<HashMap<String, LeadNotices>>,
    pub wake: Notify,
}

impl Notices {
    pub(crate) async fn decide(&self, notice: SessionNotice) -> Option<SessionNotice> {
        self.follower.caught_up().await;
        let notice = self.to_send(notice)?;
        Some(SessionNotice {
            quota_until: notice.quota_until.filter(|_| self.is_on),
            ..notice
        })
    }

    fn to_send(&self, notice: SessionNotice) -> Option<SessionNotice> {
        let mut leads = self.leads();
        let everyone = self.live.all();
        let Some((lead, until)) = self.team_at_its_limit(&notice, &everyone) else {
            let ruling = self.rule_on(&notice, &everyone, &mut leads);
            return (ruling == Ruling::Send).then_some(notice);
        };
        let told = leads.entry(lead.session.id.clone()).or_default();
        told.is_new_limit(until).then(|| as_session(lead, notice))
    }

    fn team_at_its_limit<'a>(
        &self,
        notice: &SessionNotice,
        everyone: &'a [Seen],
    ) -> Option<(&'a Seen, i64)> {
        let until = notice.quota_until?;
        let place = place_of(notice);
        let of = everyone.iter().find(|seen| seen.place == place)?;
        let lead = match &of.session.lead {
            Some(lead) => everyone
                .iter()
                .find(|seen| seen.session.id == lead.session)?,
            None => of,
        };
        workers_of(everyone, &lead.session.id).next()?;
        self.live
            .paused(&lead.place.machine, &lead.session.agent_id)?;
        Some((lead, until))
    }

    fn leads(&self) -> MutexGuard<'_, HashMap<String, LeadNotices>> {
        self.leads.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn is_of_another_hub(&self, seen: &Seen) -> bool {
        let team = seen.session.team.as_ref().map(|team| &team.hub);
        team.or(seen.lost_hold.as_ref())
            .is_some_and(|hub| *hub != self.own)
    }

    fn is_followed(&self, seen: &Seen, leads: &HashMap<String, LeadNotices>) -> bool {
        let id = &seen.session.id;
        let has_team =
            seen.session.team.is_some() || seen.lost_hold.is_some() || self.live.is_opening_for(id);
        !self.is_of_another_hub(seen) && (has_team || leads.contains_key(id))
    }

    fn rule_on(
        &self,
        notice: &SessionNotice,
        everyone: &[Seen],
        leads: &mut HashMap<String, LeadNotices>,
    ) -> Ruling {
        let place = place_of(notice);
        let Some(of) = everyone.iter().find(|seen| seen.place == place) else {
            return rule(notice, ALONE);
        };
        let id = &of.session.id;
        if let Some(lead) = &of.session.lead {
            let lead = everyone.iter().find(|seen| seen.session.id == lead.session);
            let has_lead = lead.is_some_and(|lead| lead.session.state != SessionState::Ended);
            return rule(notice, Standing::Worker { has_lead });
        }
        if notice.for_worker || !self.is_followed(of, leads) {
            return rule(notice, ALONE);
        }
        let has_team = of.session.team.is_some();
        let team_goes_on =
            self.live.is_opening_for(id) || (has_team && workers_of(everyone, id).any(goes_on));
        let is_changing = self.turns.is_taken(id);
        let lead = leads.entry(id.clone()).or_default();
        let ruling = lead.rule(notice, of, team_goes_on, is_changing);
        if ruling == Ruling::Send {
            self.live.forget_lost_hold(&place);
        }
        self.wake.notify_one();
        ruling
    }

    pub(crate) async fn run(self: Arc<Self>, mut closing: watch::Receiver<bool>) {
        let mut changes = self.live.changes();
        loop {
            for lead in self.to_settle() {
                let this = self.clone();
                tokio::spawn(async move { this.settle(&lead).await });
            }
            tokio::select! {
                changed = changes.changed() => if changed.is_err() {
                    return;
                },
                () = self.wake.notified() => {}
                _ = closing.wait_for(|closing| *closing) => return,
            }
        }
    }

    fn to_settle(&self) -> Vec<Place> {
        let mut leads = self.leads();
        let mut everyone = self.live.all();
        for seen in &mut everyone {
            let lead = leads.get(&seen.session.id);
            if lead.is_some_and(|lead| lead.unwritten == Some(false)) {
                self.live.forget_lost_hold(&seen.place);
                seen.lost_hold = None;
            }
        }
        leads.retain(|id, _| {
            let seen = everyone.iter().find(|seen| seen.session.id == *id);
            seen.is_some_and(|seen| !self.is_of_another_hub(seen))
        });
        let mut to_settle = Vec::new();
        for seen in everyone.iter().filter(|seen| seen.is_online) {
            let id = &seen.session.id;
            if !self.is_followed(seen, &leads) {
                continue;
            }
            let lead = leads.entry(id.clone()).or_default();
            let is_read_since =
                |since: &mut u64| self.live.was_read_after(&seen.place.machine, *since);
            lead.unsure_since.take_if(is_read_since);
            lead.follow(seen);
            self.live.hold_is_on_the_new_team(&seen.place);
            let team = seen.session.team.as_ref();
            let has_work = team.is_some_and(|team| lead.is_unwritten(team))
                || self.may_let_go(seen, &everyone, lead);
            if has_work && !lead.is_settling {
                lead.is_settling = true;
                to_settle.push(seen.place.clone());
            }
        }
        to_settle
    }

    fn may_let_go(&self, seen: &Seen, everyone: &[Seen], lead: &LeadNotices) -> bool {
        let session = &seen.session;
        session.lead.is_none()
            && !self.is_of_another_hub(seen)
            && lead.is_held(seen)
            && session.state == SessionState::Running
            && !session.turn_running
            && !seen.is_about_to_run
            && !self.live.is_opening_for(&session.id)
            && seen.is_online
            && self.live.is_whole(&seen.place.machine)
            && !lead.will_hear_of(seen.last_end)
            && workers_of(everyone, &session.id).all(is_surely_quiet)
    }

    async fn settle(&self, place: &Place) {
        let _turn = self.turns.turn(&place.session).await;
        self.follower.caught_up().await;
        if let Some(notice) = self.let_go_of(place) {
            (self.tell)(notice);
        }
        let written = match self.team_to_write(place) {
            Some((lead, team)) => write_team(&self.acting, &lead, Some(team)).await,
            None => Ok(()),
        };
        if let Some(lead) = self.leads().get_mut(&place.session) {
            lead.is_settling = false;
            if let Err(ActError::Unknown | ActError::Offline { .. }) = written {
                lead.unsure_since = Some(self.live.now());
            }
        }
        match written {
            Ok(()) => self.wake.notify_one(),
            Err(ActError::Refused { code, .. }) if code == TEAM_TAKEN => {}
            Err(e) => self.log.error(&format!(
                "Couldn't note whether a done of session {} is held back: {e:?}",
                place.session
            )),
        }
    }

    fn let_go_of(&self, place: &Place) -> Option<SessionNotice> {
        let mut leads = self.leads();
        let everyone = self.live.all();
        let seen = everyone.iter().find(|seen| seen.place == *place)?;
        let lead = leads.entry(place.session.clone()).or_default();
        if !self.may_let_go(seen, &everyone, lead) {
            return None;
        }
        lead.let_go();
        self.live.forget_lost_hold(place);
        Some(SessionNotice {
            machine: elsewhere(place),
            session: place.session.clone(),
            title: seen.session.title.clone(),
            kind: NoticeKind::Done,
            by_user: false,
            again: true,
            quota_until: None,
            for_worker: false,
        })
    }

    fn team_to_write(&self, place: &Place) -> Option<(Seen, Team)> {
        let leads = self.leads();
        let seen = self.live.get(place)?;
        if self.is_of_another_hub(&seen) {
            return None;
        }
        let team = seen.session.team.clone()?;
        let lead = leads.get(&place.session)?;
        let held = !team.held;
        lead.is_unwritten(&team)
            .then_some((seen, Team { held, ..team }))
    }
}

fn elsewhere(place: &Place) -> Option<String> {
    (place.machine != LOCAL).then(|| place.machine.clone())
}

fn as_session(seen: &Seen, notice: SessionNotice) -> SessionNotice {
    SessionNotice {
        machine: elsewhere(&seen.place),
        session: seen.session.id.clone(),
        title: seen.session.title.clone(),
        ..notice
    }
}
