use std::collections::BTreeSet;
use std::time::Duration;

use futures_util::future::join_all;
use hub_base::error::ApiError;

use super::{Failed, TeamChanges, again_if_lost, bad_lead, cant_change, is_gone, is_offline};
use crate::acting::Place;
use crate::live::Seen;
use crate::session::SessionState;

#[cfg(test)]
mod tests;

const LEAD_ENDS_WITHIN: Duration = Duration::from_secs(15);

fn has_ended(seen: &Seen) -> bool {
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
        let mut failed = self.remove_workers(&lead).await;
        if failed.is_empty() {
            failed.extend(self.remove(&lead).await.err());
        } else {
            let why = "Its workers have to be removed first.";
            failed.push(Failed::new(&lead.place, &lead.session.title, why));
        }
        Ok(failed)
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

    async fn remove_workers(&self, lead: &Seen) -> Vec<Failed> {
        let (workers, mut failed) = self.workers(lead);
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
