use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use hub_agent_base::session::MailFrom;
use hub_base::log::Log;
use hub_machines::machines::datalink::LOCAL;
use tokio::sync::watch;

use crate::act::{ActError, MailStatus, RequestClosed};
use crate::acting::{Acting, Place};
use crate::changes::write_team;
use crate::follow::Follower;
use crate::hubs::Hubs;
use crate::live::{LiveSessions, Seen};
use crate::session::{Ask, Member, Team, WaitsFor};
use crate::turns::Turns;

#[cfg(test)]
mod tests;

pub(crate) const TEAM_TAKEN: &str = "TEAM_TAKEN";

pub(crate) trait Duties: Send + Sync {
    fn result_unread(&self, lead: &Place, worker: &Place);

    fn asks_the_lead(&self, lead: &Place, worker: &Place, asks: &[Ask]);

    fn worker_gone(&self, lead: &Place, worker: &Member);

    fn lead_gone(&self, worker: &Place, lead: &Member);

    fn mail_moved(&self, lead: &Place, status: &MailStatus);

    fn request_closed(&self, worker: &Place, closed: &RequestClosed, is_new: bool);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Hub {
    pub id: String,
    pub machine: String,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Needs {
    pub unread: Vec<(Place, Place)>,
    pub asks: Vec<(Place, Place, Vec<Ask>)>,
    pub misnamed: Vec<Place>,
    pub gone: Vec<(Place, Member)>,
    pub leadless: Vec<(Place, Member)>,
    pub to_read: HashSet<String>,
}

pub(crate) struct Check {
    pub own: Hub,
    pub live: Arc<LiveSessions>,
    pub hubs: Arc<dyn Hubs>,
    pub acting: Arc<Acting>,
    pub follower: Follower,
    pub turns: Arc<Turns>,
    pub duties: Arc<dyn Duties>,
    pub log: Log,
    pub closing: watch::Receiver<bool>,
}

enum Missing {
    No,
    OnceRead(String),
    Surely,
}

pub(crate) struct Everyone {
    pub seen: Vec<Seen>,
    pub hubs: HashMap<String, Hub>,
}

fn unanswered(asks: &[Ask]) -> Vec<Ask> {
    let mut asks = asks.to_vec();
    asks.retain(|ask| ask.to == WaitsFor::Lead && ask.outcome.is_none());
    asks
}

impl Everyone {
    pub(crate) fn now(own: &Hub, hubs: &dyn Hubs, live: &LiveSessions) -> Everyone {
        let mut known = HashMap::from([(LOCAL.to_string(), own.clone())]);
        for machine in hubs.machines() {
            if let Some(id) = machine.hub {
                let name = machine.name;
                known.insert(machine.id, Hub { id, machine: name });
            }
        }
        Everyone {
            seen: live.all(),
            hubs: known,
        }
    }

    pub(crate) fn is_known(&self, live: &LiveSessions, seen: &Seen) -> bool {
        seen.is_online && live.is_whole(&seen.place.machine)
    }

    fn teams_of<'a>(&'a self, own: &'a Hub) -> impl Iterator<Item = (&'a Place, &'a Team)> {
        let teams = self
            .seen
            .iter()
            .filter_map(|seen| Some((&seen.place, seen.session.team.as_ref()?)));
        teams.filter(|(_, team)| team.hub == own.id)
    }

    pub(crate) fn workers_of<'a>(&'a self, lead: &'a Place) -> impl Iterator<Item = &'a Seen> {
        let of_lead = |seen: &&Seen| seen.session.led_by() == Some(&*lead.session);
        self.seen.iter().filter(of_lead)
    }

    pub(crate) fn machine_of(&self, hub: &str) -> Option<&str> {
        let mut hubs = self.hubs.iter();
        let (machine, _) = hubs.find(|(_, known)| known.id == hub)?;
        Some(machine)
    }

    pub(crate) fn unnamed(&self, live: &LiveSessions, lead: &Place, team: &Team) -> Vec<Member> {
        let is_named = |id: &str| team.elsewhere.iter().any(|worker| worker.session == id);
        self.workers_of(lead)
            .filter(|worker| worker.place.machine != lead.machine)
            .filter(|worker| self.is_known(live, worker) && !is_named(&worker.session.id))
            .filter(|worker| !live.is_being_opened(lead, &worker.place))
            .filter_map(|worker| self.as_member(worker))
            .collect()
    }

    fn has_left(&self, live: &LiveSessions, lead: &Place, worker: &Member) -> bool {
        self.seen.iter().any(|seen| {
            seen.session.id == worker.session
                && self.is_known(live, seen)
                && seen.session.led_by() != Some(&lead.session)
        })
    }

    fn is_misnamed(&self, live: &LiveSessions, lead: &Place, team: &Team) -> bool {
        let mut named = team.elsewhere.iter();
        !self.unnamed(live, lead, team).is_empty()
            || named.any(|worker| self.has_left(live, lead, worker))
    }

    pub(crate) fn named_right(
        &self,
        live: &LiveSessions,
        lead: &Place,
        mut team: Team,
    ) -> Option<Team> {
        team.elsewhere
            .retain(|worker| !self.has_left(live, lead, worker));
        let unnamed = self.unnamed(live, lead, &team);
        team.elsewhere.extend(unnamed);
        let has_workers = !team.elsewhere.is_empty() || self.workers_of(lead).next().is_some();
        has_workers.then_some(team)
    }

    pub(crate) fn as_member(&self, seen: &Seen) -> Option<Member> {
        let hub = self.hubs.get(&seen.place.machine)?;
        Some(Member {
            session: seen.session.id.clone(),
            hub: hub.id.clone(),
            title: seen.session.title.clone(),
            machine: hub.machine.clone(),
        })
    }

    pub(crate) fn mail_from(&self, seen: &Seen) -> MailFrom {
        let machine = self.hubs.get(&seen.place.machine);
        MailFrom {
            session: seen.session.id.clone(),
            title: seen.session.title.clone(),
            agent: seen.session.agent_name.clone(),
            machine: machine.map(|hub| hub.machine.clone()).unwrap_or_default(),
        }
    }
}

impl Check {
    fn everyone(&self) -> Everyone {
        Everyone::now(&self.own, self.hubs.as_ref(), &self.live)
    }

    pub(crate) fn needs(&self) -> Needs {
        let everyone = self.everyone();
        let mut needs = Needs::default();
        for (lead, team) in everyone.teams_of(&self.own) {
            for worker in everyone.workers_of(lead) {
                if !everyone.is_known(&self.live, worker) {
                    continue;
                }
                let (place, session) = (&worker.place, &worker.session);
                if session.report.is_some_and(|report| report.read < report.no) {
                    needs.unread.push((lead.clone(), place.clone()));
                }
                let asks = unanswered(&session.asks);
                if !asks.is_empty() {
                    needs.asks.push((lead.clone(), place.clone(), asks));
                }
            }
            if everyone.is_misnamed(&self.live, lead, team) {
                needs.misnamed.push(lead.clone());
            }
            self.look_for(&everyone, lead, team, &mut needs);
        }
        self.look_for_leads(&everyone, &mut needs);
        needs
    }

    fn look_for(&self, everyone: &Everyone, lead: &Place, team: &Team, needs: &mut Needs) {
        for worker in &team.elsewhere {
            match self.is_missing(everyone, lead, worker) {
                Missing::Surely => needs.gone.push((lead.clone(), worker.clone())),
                Missing::OnceRead(machine) => {
                    needs.to_read.insert(machine);
                }
                Missing::No => {}
            }
        }
    }

    fn look_for_leads(&self, everyone: &Everyone, needs: &mut Needs) {
        for worker in &everyone.seen {
            let Some(lead) = &worker.session.lead else {
                continue;
            };
            if !everyone.is_known(&self.live, worker) {
                continue;
            }
            match self.is_missing(everyone, &worker.place, lead) {
                Missing::Surely => needs.leadless.push((worker.place.clone(), lead.clone())),
                Missing::OnceRead(machine) => {
                    needs.to_read.insert(machine);
                }
                Missing::No => {}
            }
        }
    }

    fn is_missing(&self, everyone: &Everyone, by: &Place, named: &Member) -> Missing {
        let Some(machine) = everyone.machine_of(&named.hub) else {
            return Missing::No;
        };
        let place = Place::new(machine, &named.session);
        if !self.live.is_online(machine) || self.live.get(&place).is_some() {
            return Missing::No;
        }
        match self.live.was_read_since_named(by, &place) {
            Some(true) => Missing::Surely,
            Some(false) => Missing::OnceRead(machine.to_string()),
            None => Missing::No,
        }
    }

    pub(crate) fn once(self: &Arc<Self>) {
        let needs = self.needs();
        for (lead, worker) in &needs.unread {
            self.duties.result_unread(lead, worker);
        }
        for (lead, worker, asks) in &needs.asks {
            self.duties.asks_the_lead(lead, worker, asks);
        }
        for (lead, worker) in &needs.gone {
            self.duties.worker_gone(lead, worker);
        }
        for (worker, lead) in &needs.leadless {
            self.duties.lead_gone(worker, lead);
        }
        for machine in &needs.to_read {
            self.follower.read_again(machine);
        }
        for lead in needs.misnamed {
            let this = self.clone();
            tokio::spawn(async move { this.name_right(&lead).await });
        }
    }

    async fn name_right(&self, lead: &Place) {
        let _turn = self.turns.turn(&lead.session).await;
        let everyone = self.everyone();
        let mut teams = everyone.teams_of(&self.own);
        let team = teams.find(|(place, _)| *place == lead);
        let Some((seen, (_, team))) = self.live.get(lead).zip(team) else {
            return;
        };
        if !everyone.is_misnamed(&self.live, lead, team) {
            return;
        }
        let team = everyone.named_right(&self.live, lead, team.clone());
        match write_team(&self.acting, &seen, team).await {
            Ok(()) | Err(ActError::Offline { .. } | ActError::Unknown) => {}
            Err(ActError::Refused { code, .. }) if code == TEAM_TAKEN => {}
            Err(ActError::Refused { code, message }) => self.log.error(&format!(
                "Couldn't correct the workers on other machines in the team of session {}: \
                 {code}: {message}",
                lead.session
            )),
        }
    }

    pub(crate) async fn run(self: Arc<Self>) {
        let mut changes = self.live.team_changes();
        let mut closing = self.closing.clone();
        loop {
            self.once();
            tokio::select! {
                changed = changes.changed() => if changed.is_err() {
                    return;
                },
                _ = closing.wait_for(|closing| *closing) => return,
            }
        }
    }
}
