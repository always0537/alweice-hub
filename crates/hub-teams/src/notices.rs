use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use async_trait::async_trait;
use hub_base::log::Log;
use hub_machines::machines::datalink::LOCAL;
use hub_machines::push::{NoticeGate, NoticeKind, SessionNotice};

use tokio::sync::{Notify, watch};

use crate::act::ActError;
use crate::acting::{Acting, Place};
use crate::check::TEAM_TAKEN;
use crate::follow::Follower;
use crate::live::{LiveSessions, Seen};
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
        && (worker.is_new || session.turn_running || asks())
}

fn workers_of<'a>(everyone: &'a [Seen], lead: &'a str) -> impl Iterator<Item = &'a Seen> {
    everyone.iter().filter(move |seen| {
        let its_lead = seen.session.lead.as_ref();
        its_lead.is_some_and(|its_lead| its_lead.session == lead)
    })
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
    is_writing: bool,
    judged: Option<u64>,
    is_let_go: bool,
    told_ahead_of: Option<u64>,
}

impl LeadNotices {
    fn is_held(&self, team: &Team) -> bool {
        self.unwritten.unwrap_or(team.held)
    }

    fn is_new_limit(&mut self, until: i64) -> bool {
        let mut told = self.told_limits.iter();
        let is_new = told.all(|told| told.abs_diff(until) > SAME_RESET_SECS);
        if is_new {
            self.told_limits.push(until);
        }
        is_new
    }

    fn let_go(&mut self, lead: &Seen) {
        self.unwritten = Some(false);
        self.is_let_go = true;
        let own_done_may_come = lead.turns > 0 && self.judged != Some(lead.turns);
        self.told_ahead_of = own_done_may_come.then_some(lead.turns);
    }

    fn rule_done(&mut self, notice: &SessionNotice, turns: u64) -> Option<Ruling> {
        if notice.again && std::mem::take(&mut self.is_let_go) {
            return Some(Ruling::Send);
        }
        let was_told = self.told_ahead_of.take() == Some(turns);
        was_told.then_some(Ruling::Drop)
    }

    fn rule(
        &mut self,
        notice: &SessionNotice,
        lead: &Seen,
        team: &Team,
        team_goes_on: bool,
    ) -> Ruling {
        if notice.kind == NoticeKind::Done
            && let Some(ruling) = self.rule_done(notice, lead.turns)
        {
            return ruling;
        }
        let is_held = self.is_held(team);
        let ruling = rule(
            notice,
            Standing::Lead {
                team_goes_on,
                is_held,
            },
        );
        match ruling {
            Ruling::Send => self.unwritten = Some(false),
            Ruling::Hold => self.unwritten = Some(true),
            Ruling::Drop => {}
        }
        if notice.kind != NoticeKind::NeedsYou {
            self.judged = Some(lead.turns);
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
        let everyone = self.live.all();
        let Some((lead, until)) = self.team_at_its_limit(&notice, &everyone) else {
            return (self.rule_on(&notice, &everyone) == Ruling::Send).then_some(notice);
        };
        let mut leads = self.leads();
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

    fn team_of<'a>(&self, seen: &'a Seen) -> Option<&'a Team> {
        let team = seen.session.team.as_ref();
        team.filter(|team| team.hub == self.own && seen.session.lead.is_none())
    }

    fn rule_on(&self, notice: &SessionNotice, everyone: &[Seen]) -> Ruling {
        let place = place_of(notice);
        let Some(of) = everyone.iter().find(|seen| seen.place == place) else {
            return rule(notice, ALONE);
        };
        if let Some(lead) = &of.session.lead {
            let lead = everyone.iter().find(|seen| seen.session.id == lead.session);
            let has_lead = lead.is_some_and(|lead| lead.session.state != SessionState::Ended);
            return rule(notice, Standing::Worker { has_lead });
        }
        let Some(team) = self.team_of(of) else {
            return rule(notice, ALONE);
        };
        let team_goes_on = workers_of(everyone, &of.session.id).any(goes_on);
        let mut leads = self.leads();
        let lead = leads.entry(of.session.id.clone()).or_default();
        let ruling = lead.rule(notice, of, team, team_goes_on);
        self.wake.notify_one();
        ruling
    }

    pub(crate) async fn run(self: Arc<Self>, mut closing: watch::Receiver<bool>) {
        let mut changes = self.live.changes();
        loop {
            self.look_at_teams().await;
            tokio::select! {
                changed = changes.changed() => if changed.is_err() {
                    return;
                },
                () = self.wake.notified() => {}
                _ = closing.wait_for(|closing| *closing) => return,
            }
        }
    }

    async fn look_at_teams(self: &Arc<Self>) {
        if self.holds_any() {
            self.follower.caught_up().await;
            for notice in self.let_go() {
                (self.tell)(notice);
            }
        }
        for lead in self.to_write() {
            let this = self.clone();
            tokio::spawn(async move { this.write(&lead).await });
        }
    }

    fn holds_any(&self) -> bool {
        let leads = self.leads();
        self.live.all().iter().any(|seen| {
            self.team_of(seen).is_some_and(|team| {
                let lead = leads.get(&seen.session.id);
                lead.map_or(team.held, |lead| lead.is_held(team))
            })
        })
    }

    fn let_go(&self) -> Vec<SessionNotice> {
        let everyone = self.live.all();
        let mut leads = self.leads();
        let mut told = Vec::new();
        for seen in &everyone {
            let session = &seen.session;
            let Some(team) = self.team_of(seen) else {
                continue;
            };
            let is_idle = session.state == SessionState::Running && !session.turn_running;
            let is_known = seen.is_online && self.live.is_whole(&seen.place.machine);
            let lead = leads.entry(session.id.clone()).or_default();
            if is_idle
                && is_known
                && lead.is_held(team)
                && workers_of(&everyone, &session.id).all(is_surely_quiet)
            {
                lead.let_go(seen);
                told.push(SessionNotice {
                    machine: elsewhere(&seen.place),
                    session: session.id.clone(),
                    title: session.title.clone(),
                    kind: NoticeKind::Done,
                    by_user: false,
                    again: true,
                    quota_until: None,
                });
            }
        }
        told
    }

    fn to_write(&self) -> Vec<Place> {
        let everyone = self.live.all();
        let mut leads = self.leads();
        leads.retain(|id, _| everyone.iter().any(|seen| seen.session.id == *id));
        let mut to_write = Vec::new();
        for seen in everyone.iter().filter(|seen| seen.is_online) {
            let Some(lead) = leads.get_mut(&seen.session.id) else {
                continue;
            };
            if lead.unwritten.is_some() && !lead.is_writing {
                lead.is_writing = true;
                to_write.push(seen.place.clone());
            }
        }
        to_write
    }

    fn team_to_write(&self, place: &Place) -> Option<Team> {
        let seen = self.live.get(place);
        let team = seen.as_ref().and_then(|seen| self.team_of(seen));
        let mut leads = self.leads();
        let lead = leads.get_mut(&place.session)?;
        let changed = team
            .zip(lead.unwritten)
            .filter(|(team, held)| team.held != *held);
        let Some((team, held)) = changed else {
            lead.unwritten = None;
            return None;
        };
        Some(Team {
            held,
            ..team.clone()
        })
    }

    async fn write(&self, place: &Place) {
        let _turn = self.turns.turn(&place.session).await;
        let written = match self.team_to_write(place) {
            Some(team) => {
                let was = Some(self.own.clone());
                self.acting.set_team(place, Some(team), was).await
            }
            None => {
                self.no_longer_writing(place);
                self.wake.notify_one();
                return;
            }
        };
        self.no_longer_writing(place);
        match written {
            Ok(_) => self.wake.notify_one(),
            Err(ActError::Refused { code, .. }) if code == TEAM_TAKEN => {}
            Err(e) => self.log.error(&format!(
                "Couldn't note whether a done of session {} is held back: {e:?}",
                place.session
            )),
        }
    }

    fn no_longer_writing(&self, place: &Place) {
        if let Some(lead) = self.leads().get_mut(&place.session) {
            lead.is_writing = false;
        }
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
