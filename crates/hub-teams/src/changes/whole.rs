use std::collections::BTreeSet;
use std::time::Duration;

use axum::http::StatusCode;
use futures_util::future::join_all;
use hub_base::error::ApiError;
use hub_machines::machines::datalink::LOCAL;

use super::{Failed, TeamChanges, again_if_lost, bad_lead, cant_change, is_gone, is_offline};
use crate::act::ActError;
use crate::acting::Place;
use crate::live::Seen;
use crate::session::SessionState;

#[cfg(test)]
mod tests;

const AGENT_NOT_FOUND: &str = "NOT_FOUND";

const LEAD_ENDS_WITHIN: Duration = Duration::from_secs(15);

pub(super) fn has_ended(seen: &Seen) -> bool {
    seen.session.state == SessionState::Ended
}

impl TeamChanges {
    pub(crate) async fn end_team(&self, lead: &Place) -> Result<Vec<Failed>, ApiError> {
        self.follower.caught_up().await;
        let lead = self.lead(lead)?;
        let (workers, mut failed) = self.workers(&lead);
        let running = workers
            .iter()
            .chain([&lead])
            .filter(|seen| !has_ended(seen));
        let ended = join_all(running.map(|seen| self.end(seen))).await;
        failed.extend(ended.into_iter().filter_map(Result::err));
        Ok(failed)
    }

    pub(crate) async fn remove_team(&self, lead: &Place) -> Result<Vec<Failed>, ApiError> {
        self.follower.caught_up().await;
        let its_own = BTreeSet::from([lead.session.clone()]);
        let _turns = self.turns_of(|| its_own.clone()).await;
        let lead = self.lead(lead)?;
        if let Err(e) = self.end_and_wait(&lead).await {
            return Ok(vec![e]);
        }
        let mut failed = self.remove_workers(&lead, |_| true).await;
        if failed.is_empty() {
            failed.extend(self.remove(&lead).await.err());
        } else {
            let why = "Its workers have to be removed first.";
            failed.push(Failed::new(&lead.place, &lead.session.title, why));
        }
        Ok(failed)
    }

    pub(crate) async fn remove_agent(
        &self,
        machine: &str,
        agent: &str,
    ) -> Result<Vec<Failed>, ApiError> {
        self.follower.caught_up().await;
        self.check_machine(machine)?;
        let is_of_agent =
            |seen: &Seen| seen.place.machine == machine && seen.session.agent_id == agent;
        let leads = || self.leads_of_others(is_of_agent);
        let ids = || leads().into_iter().map(|lead| lead.session.id).collect();
        let _turns = self.turns_of(ids).await;
        let leads = leads();
        if let Some(why) = leads.iter().find_map(|lead| self.why_not_its_team(lead)) {
            return Err(cant_change(why));
        }
        let ended = join_all(leads.iter().map(|lead| self.end_and_wait(lead))).await;
        let failed: Vec<Failed> = ended.into_iter().filter_map(Result::err).collect();
        if !failed.is_empty() {
            return Ok(failed);
        }
        let removing = leads
            .iter()
            .map(|lead| self.remove_workers(lead, |worker| !is_of_agent(worker)));
        let failed = join_all(removing).await.concat();
        if failed.is_empty() {
            self.remove_only_the_agent(machine, agent).await?;
        }
        Ok(failed)
    }

    fn check_machine(&self, id: &str) -> Result<(), ApiError> {
        if id == LOCAL {
            return Ok(());
        }
        let machines = self.hubs.machines();
        let machine = machines.iter().find(|machine| machine.id == id);
        let machine = machine.ok_or_else(ApiError::machine_not_found)?;
        let name = &machine.name;
        if !self.live.is_online(id) {
            return Err(cant_change(format!("{name} is offline.")));
        }
        self.check_read(id, name)
    }

    pub(super) fn check_read(&self, machine: &str, name: &str) -> Result<(), ApiError> {
        if self.live.is_whole(machine) {
            return Ok(());
        }
        let why = format!("The sessions on {name} are still being read. Try again.");
        Err(cant_change(why))
    }

    fn leads_of_others(&self, is_of_agent: impl Fn(&Seen) -> bool) -> Vec<Seen> {
        let everyone = self.everyone();
        let leads = everyone.seen.iter().filter(|seen| {
            let mut workers = everyone.workers_of(&seen.place);
            let team = seen.session.team.as_ref();
            is_of_agent(seen)
                && (workers.any(|worker| !is_of_agent(worker))
                    || !self.not_seen(&everyone, team).is_empty())
        });
        leads.cloned().collect()
    }

    async fn remove_only_the_agent(&self, machine: &str, agent: &str) -> Result<(), ApiError> {
        let mut removed = self.acting.remove_agent(machine, agent).await;
        if removed == Err(ActError::Unknown) {
            removed = match self.acting.remove_agent(machine, agent).await {
                Err(ActError::Refused { code, .. }) if code == AGENT_NOT_FOUND => Ok(()),
                told => told,
            };
        }
        removed.map_err(|e| match e {
            ActError::Refused { code, message } if code == AGENT_NOT_FOUND => {
                ApiError::new(StatusCode::NOT_FOUND, AGENT_NOT_FOUND, message)
            }
            ActError::Refused { message, .. } => cant_change(message),
            ActError::Offline { machine } => cant_change(format!("{machine} is offline.")),
            ActError::Unknown => {
                cant_change("The connection was lost before the agent was removed. Try again.")
            }
        })
    }

    fn lead(&self, place: &Place) -> Result<Seen, ApiError> {
        let lead = self.find(place)?;
        if lead.session.lead.is_some() {
            return Err(bad_lead());
        }
        match self.why_not_its_team(&lead) {
            Some(why) => Err(cant_change(why)),
            None => Ok(lead),
        }
    }

    fn workers(&self, lead: &Seen) -> (Vec<Seen>, Vec<Failed>) {
        let everyone = self.everyone();
        let seen = everyone.workers_of(&lead.place).cloned().collect();
        let not_seen = self.not_seen(&everyone, lead.session.team.as_ref());
        let failed = not_seen
            .into_iter()
            .map(|why| Failed::new(&lead.place, &lead.session.title, why));
        (seen, failed.collect())
    }

    async fn end(&self, seen: &Seen) -> Result<(), Failed> {
        match again_if_lost(|| self.acting.end(&seen.place)).await {
            Err(e) if !is_gone(&e) => Err(Failed::of(&seen.place, &seen.session.title, e)),
            _ => Ok(()),
        }
    }

    async fn end_and_wait(&self, lead: &Seen) -> Result<(), Failed> {
        let (place, title) = (&lead.place, &lead.session.title);
        if !lead.is_online {
            let machines = self.hubs.machines();
            let machine = machines.iter().find(|machine| machine.id == place.machine);
            let name = machine.map_or(place.machine.as_str(), |machine| &machine.name);
            return Err(Failed::new(place, title, is_offline(title, name)));
        }
        if has_ended(lead) {
            return Ok(());
        }
        self.end(lead).await?;
        let ended = self
            .live
            .wait_until(|live| live.get(place).is_none_or(|seen| has_ended(&seen)));
        let waited = tokio::time::timeout(LEAD_ENDS_WITHIN, ended).await;
        waited.map_err(|_| {
            let seconds = LEAD_ENDS_WITHIN.as_secs();
            let why = format!("\"{title}\" did not end within {seconds} seconds. Try again.");
            Failed::new(place, title, why)
        })
    }

    async fn remove_workers(&self, lead: &Seen, goes: impl Fn(&Seen) -> bool) -> Vec<Failed> {
        let (mut workers, mut failed) = self.workers(lead);
        workers.retain(|worker| goes(worker));
        let removed = join_all(workers.iter().map(|worker| self.remove(worker))).await;
        failed.extend(removed.into_iter().filter_map(Result::err));
        failed
    }

    async fn remove(&self, seen: &Seen) -> Result<(), Failed> {
        match again_if_lost(|| self.acting.remove(&seen.place)).await {
            Err(e) if !is_gone(&e) => Err(Failed::of(&seen.place, &seen.session.title, e)),
            _ => Ok(()),
        }
    }
}
