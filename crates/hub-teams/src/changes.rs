use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

use axum::http::StatusCode;
use hub_agent_base::session::MailFrom;
use hub_base::error::ApiError;
use hub_base::log::Log;
use hub_machines::machines::datalink::LOCAL;
use serde::Serialize;
use tokio::sync::OwnedMutexGuard;

use crate::act::{ActError, Report, TeamMail};
use crate::acting::{Acting, Place};
use crate::check::{Everyone, Hub, TEAM_TAKEN};
use crate::follow::Follower;
use crate::hubs::{Hubs, Machine};
use crate::live::{LiveSessions, Seen};
use crate::session::{Member, Team};
use crate::sight::is_own;
use crate::turns::Turns;

mod gone;
mod moving;
mod whole;

pub(crate) use gone::TeamDuties;
use moving::{Unfinished, Unsure};

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Failed {
    pub session: Place,
    pub title: String,
    pub message: String,
}

pub(crate) struct TeamChanges {
    pub own: Hub,
    pub live: Arc<LiveSessions>,
    pub hubs: Arc<dyn Hubs>,
    pub acting: Arc<Acting>,
    pub follower: Follower,
    pub turns: Arc<Turns>,
    pub log: Log,
    pub unfinished: Mutex<HashMap<String, Unfinished>>,
    pub unsure: Mutex<Unsure>,
}

fn cant_change(why: impl Into<String>) -> ApiError {
    ApiError::new(StatusCode::CONFLICT, "CANT_CHANGE_TEAM", why)
}

fn bad_lead() -> ApiError {
    ApiError::new(
        StatusCode::BAD_REQUEST,
        "BAD_LEAD",
        "This session can't be the lead.",
    )
}

fn is_offline(title: &str, machine: &str) -> String {
    format!("\"{title}\" is on {machine}, which is offline.")
}

fn is_gone(e: &ActError) -> bool {
    matches!(e, ActError::Refused { code, .. } if code == "SESSION_NOT_FOUND")
}

async fn again_if_lost<T, F>(ask: impl Fn() -> F) -> Result<T, ActError>
where
    F: Future<Output = Result<T, ActError>>,
{
    match ask().await {
        Err(ActError::Unknown) => ask().await,
        told => told,
    }
}

impl Failed {
    fn new(session: &Place, title: &str, message: impl Into<String>) -> Failed {
        Failed {
            session: session.clone(),
            title: title.to_string(),
            message: message.into(),
        }
    }

    fn of(session: &Place, title: &str, e: ActError) -> Failed {
        let message = match e {
            ActError::Offline { machine } => is_offline(title, &machine),
            ActError::Refused { message, .. } => message,
            ActError::Unknown => {
                format!("The connection was lost before \"{title}\" answered. Try again.")
            }
        };
        Failed::new(session, title, message)
    }
}

impl TeamChanges {
    fn everyone(&self) -> Everyone {
        Everyone::now(&self.own, self.hubs.as_ref(), &self.live)
    }

    fn find(&self, place: &Place) -> Result<Seen, ApiError> {
        let machines = self.hubs.machines();
        let is_known = |id: &str| id == LOCAL || machines.iter().any(|machine| machine.id == id);
        if !is_known(&place.machine) {
            return Err(ApiError::machine_not_found());
        }
        self.live.get(place).ok_or_else(|| {
            ApiError::new(
                StatusCode::NOT_FOUND,
                "SESSION_NOT_FOUND",
                "Session not found.",
            )
        })
    }

    async fn turns_of(&self, leads: impl Fn() -> BTreeSet<String>) -> Vec<OwnedMutexGuard<()>> {
        loop {
            let wanted = leads();
            let held = self.turns.in_order(&wanted).await;
            if leads() == wanted {
                return held;
            }
        }
    }

    fn why_out_of_reach(&self, everyone: &Everyone, member: &Member) -> Option<String> {
        let (title, name) = (&member.title, &member.machine);
        let Some(machine) = everyone.machine_of(&member.hub) else {
            return Some(format!(
                "\"{title}\" is on {name}, which this Hub doesn't know."
            ));
        };
        if !self.live.is_online(machine) {
            Some(is_offline(title, name))
        } else if !self.live.is_whole(machine) {
            Some(format!(
                "\"{title}\" is on {name}, whose sessions are still being read. Try again."
            ))
        } else {
            None
        }
    }

    fn not_seen(&self, everyone: &Everyone, team: Option<&Team>) -> Vec<String> {
        let named = team.into_iter().flat_map(|team| &team.elsewhere);
        named
            .filter(|worker| {
                let mut seen = everyone.seen.iter();
                !seen.any(|seen| seen.session.id == worker.session)
            })
            .filter_map(|worker| self.why_out_of_reach(everyone, worker))
            .collect()
    }

    async fn check_changeable(&self, sessions: &[&Seen]) -> Result<(), ApiError> {
        let machines = self.hubs.machines();
        let mut launched = HashMap::new();
        for seen in sessions {
            let id = &seen.place.machine;
            if id != LOCAL && !launched.contains_key(id) {
                launched.insert(id.clone(), self.hubs.owners_on(id).await);
            }
        }
        for seen in sessions {
            let id = &seen.place.machine;
            let machine = machines.iter().find(|machine| machine.id == *id);
            if let Some(why) = self.why_not(seen, machine, launched.get(id)) {
                return Err(cant_change(why));
            }
        }
        Ok(())
    }

    fn why_not(
        &self,
        seen: &Seen,
        machine: Option<&Machine>,
        launched: Option<&HashMap<String, String>>,
    ) -> Option<String> {
        let title = &seen.session.title;
        if let Some(machine) = machine {
            if !seen.is_online {
                return Some(is_offline(title, &machine.name));
            }
            if !machine.has_teams || machine.hub.is_none() {
                let name = &machine.name;
                return Some(format!(
                    "\"{title}\" is on {name}. Update Alweice Hub there first."
                ));
            }
        }
        if !is_own(seen, launched) {
            return Some(format!(
                "\"{title}\" belongs to another Hub. Take it over first."
            ));
        }
        self.why_not_its_team(seen)
    }

    fn why_not_its_team(&self, lead: &Seen) -> Option<String> {
        let team = lead.session.team.as_ref()?;
        (team.hub != self.own.id).then(|| {
            let title = &lead.session.title;
            format!("Another Hub runs the team of \"{title}\". Take it over first.")
        })
    }

    fn mail_from(&self, everyone: &Everyone, seen: &Seen) -> MailFrom {
        let machine = everyone.hubs.get(&seen.place.machine);
        MailFrom {
            session: seen.session.id.clone(),
            title: seen.session.title.clone(),
            agent: seen.session.agent_name.clone(),
            machine: machine.map(|hub| hub.machine.clone()).unwrap_or_default(),
        }
    }

    async fn report_of(&self, session: &Place) -> Result<Report, ActError> {
        again_if_lost(|| self.acting.report(session)).await
    }

    async fn tell(&self, to: &Place, mail: &TeamMail) -> Result<(), ActError> {
        let told = again_if_lost(|| self.acting.mail(to, mail.clone())).await;
        told.map(|_| ())
    }

    async fn write_team(&self, lead: &Seen, team: Option<Team>) -> Result<(), ActError> {
        let was = lead.session.team.as_ref().map(|team| team.hub.clone());
        let now = team.as_ref().map(|team| team.hub.clone());
        let write = |was: Option<String>| self.acting.set_team(&lead.place, team.clone(), was);
        let mut written = write(was.clone()).await;
        if written == Err(ActError::Unknown) {
            written = match write(now).await {
                Err(ActError::Refused { code, .. }) if code == TEAM_TAKEN => write(was).await,
                told => told,
            };
        }
        written.map(|_| ())
    }

    async fn settle_team(&self, lead: &Place) -> Result<(), Failed> {
        let Some(seen) = self.live.get(lead) else {
            return Ok(());
        };
        if self.why_not_its_team(&seen).is_some() {
            return Ok(());
        }
        let team = self.team_of(&seen);
        if team == seen.session.team {
            return Ok(());
        }
        let written = self.write_team(&seen, team).await;
        match written {
            Err(e) if !is_gone(&e) => Err(Failed::of(lead, &seen.session.title, e)),
            _ => Ok(()),
        }
    }

    fn team_of(&self, lead: &Seen) -> Option<Team> {
        let everyone = self.everyone();
        let mut team = lead.session.team.clone().unwrap_or_else(|| Team {
            hub: self.own.id.clone(),
            held: false,
            elsewhere: Vec::new(),
        });
        let has_left = |worker: &Member| {
            everyone.seen.iter().any(|seen| {
                let its_lead = seen.session.lead.as_ref();
                seen.session.id == worker.session
                    && everyone.is_known(&self.live, seen)
                    && its_lead.is_none_or(|its_lead| its_lead.session != lead.session.id)
            })
        };
        team.elsewhere.retain(|worker| !has_left(worker));
        let unnamed = everyone.unnamed(&self.live, &lead.place, &team);
        team.elsewhere.extend(unnamed);
        let has_workers =
            !team.elsewhere.is_empty() || everyone.workers_of(&lead.place).next().is_some();
        has_workers.then_some(team)
    }
}
