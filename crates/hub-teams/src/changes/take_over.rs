use axum::http::StatusCode;
use hub_base::error::ApiError;

use super::whole::has_ended;
use super::{Failed, TeamChanges, again_if_lost, is_gone};
use crate::act::ActError;
use crate::acting::Place;
use crate::check::{Everyone, TEAM_TAKEN};
use crate::live::Seen;
use crate::open::TAKEN;

#[cfg(test)]
mod tests;

fn lead_of(everyone: &Everyone, asked: &Seen) -> Option<Seen> {
    let Some(lead) = &asked.session.lead else {
        let has_workers = everyone.workers_of(&asked.place).next().is_some();
        return (asked.session.team.is_some() || has_workers).then(|| asked.clone());
    };
    let mut seen = everyone.seen.iter();
    seen.find(|seen| seen.session.id == lead.session).cloned()
}

fn ended_meanwhile(e: &ActError) -> bool {
    matches!(e, ActError::Refused { code, .. } if code == "SESSION_ENDED")
}

fn failed(seen: &Seen, e: ActError) -> Failed {
    Failed::of(&seen.place, &seen.session.title, e)
}

impl TeamChanges {
    pub(crate) async fn take_over(&self, session: &Place) -> Result<Vec<Failed>, ApiError> {
        self.follower.caught_up().await;
        let _turns = self.turns_of(|| self.leads_in(session, None)).await;
        let asked = self.find(session)?;
        let everyone = self.everyone();
        let Some(lead) = lead_of(&everyone, &asked) else {
            let taken = self.take(&asked).await;
            return Ok(taken.err().map(|e| failed(&asked, e)).into_iter().collect());
        };
        let workers = everyone.workers_of(&lead.place).cloned();
        let members: Vec<Seen> = [lead.clone()].into_iter().chain(workers).collect();
        match self.run_team(&lead).await {
            Ok(()) => Ok(self.take_members(&lead, &members).await),
            Err(ActError::Refused { code, message }) if code == TEAM_TAKEN => {
                Err(ApiError::new(StatusCode::CONFLICT, TEAM_TAKEN, message))
            }
            Err(e) => Ok(vec![failed(&lead, e)]),
        }
    }

    async fn run_team(&self, lead: &Seen) -> Result<(), ActError> {
        let team = lead.session.team.clone();
        let mut team = team.unwrap_or_else(|| self.new_team());
        team.hub.clone_from(&self.own.id);
        self.write_team(lead, Some(team)).await
    }

    async fn take_members(&self, lead: &Seen, members: &[Seen]) -> Vec<Failed> {
        let mut not_taken = Vec::new();
        for member in members.iter().filter(|member| !has_ended(member)) {
            let taken = if self.lost_team(&lead.place) {
                Err(ActError::refused(TEAM_TAKEN, TAKEN))
            } else {
                self.take(member).await
            };
            match taken {
                Err(e) if !is_gone(&e) && !ended_meanwhile(&e) => {
                    not_taken.push(failed(member, e));
                }
                _ => {}
            }
        }
        not_taken
    }

    fn lost_team(&self, lead: &Place) -> bool {
        let lead = self.live.get(lead);
        lead.is_some_and(|lead| self.why_not_its_team(&lead).is_some())
    }

    async fn take(&self, seen: &Seen) -> Result<(), ActError> {
        let taken = again_if_lost(|| self.acting.take_over(&seen.place)).await;
        taken.map(|_| ())
    }
}
