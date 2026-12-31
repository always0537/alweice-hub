use std::sync::{Arc, Weak};

use async_trait::async_trait;
use hub_machines::machines::datalink::LOCAL;
use hub_machines::push::{NoticeGate, NoticeKind, SessionNotice};

use crate::acting::Place;
use crate::follow::Follower;
use crate::live::{LiveSessions, Seen};
use crate::session::SessionState;
use crate::state::Inner;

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

pub(crate) struct Notices {
    pub own: String,
    pub live: Arc<LiveSessions>,
    pub follower: Follower,
}

impl Notices {
    pub(crate) async fn decide(&self, notice: SessionNotice) -> Option<SessionNotice> {
        self.follower.caught_up().await;
        let standing = self.standing(&place_of(&notice));
        (rule(&notice, standing) == Ruling::Send).then_some(notice)
    }

    fn standing(&self, place: &Place) -> Standing {
        let everyone = self.live.all();
        let Some(of) = everyone.iter().find(|seen| seen.place == *place) else {
            return ALONE;
        };
        if let Some(lead) = &of.session.lead {
            let lead = everyone.iter().find(|seen| seen.session.id == lead.session);
            return Standing::Worker {
                has_lead: lead.is_some_and(|lead| lead.session.state != SessionState::Ended),
            };
        }
        let team = of.session.team.as_ref();
        match team.filter(|team| team.hub == self.own) {
            Some(team) => Standing::Lead {
                team_goes_on: workers_of(&everyone, &of.session.id).any(goes_on),
                is_held: team.held,
            },
            None => ALONE,
        }
    }
}
