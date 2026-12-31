use axum::http::StatusCode;
use hub_base::error::ApiError;

use super::whole::has_ended;
use super::{Failed, TeamChanges, again_if_lost, is_gone};
use crate::act::ActError;
use crate::acting::Place;
use crate::check::TEAM_TAKEN;
use crate::live::Seen;
use crate::open::TAKEN;

mod members;
#[cfg(test)]
mod tests;

use members::{NotTaken, WholeTeam};

fn ended_meanwhile(e: &ActError) -> bool {
    matches!(e, ActError::Refused { code, .. } if code == "SESSION_ENDED")
}

fn failed(seen: &Seen, e: ActError) -> Failed {
    Failed::of(&seen.place, &seen.session.title, e)
}

impl TeamChanges {
    pub(crate) async fn take_over(&self, session: &Place) -> Result<Vec<Failed>, NotTaken> {
        self.follower.caught_up().await;
        let _turns = self.turns_of(|| self.leads_in(session, None)).await;
        let asked = self.find(session)?;
        let Some(WholeTeam { lead, workers }) = self.its_team(&asked)? else {
            let taken = self.take(&asked).await;
            return Ok(taken.err().map(|e| failed(&asked, e)).into_iter().collect());
        };
        match self.run_team(&lead).await {
            Ok(()) => Ok(self.take_members(&lead, &workers).await),
            Err(ActError::Refused { code, message }) if code == TEAM_TAKEN => {
                Err(ApiError::new(StatusCode::CONFLICT, TEAM_TAKEN, message).into())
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

    async fn take_members(&self, lead: &Seen, workers: &[Seen]) -> Vec<Failed> {
        let mut not_taken = Vec::new();
        let members = [lead].into_iter().chain(workers);
        for member in members.filter(|member| !has_ended(member)) {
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
