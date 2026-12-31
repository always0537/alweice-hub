use std::sync::Arc;

use hub_agent_base::session::{LeftHow, MailFrom, ReportState};

use super::moving::report_mail;
use super::{TeamChanges, is_gone};
use crate::act::{ActError, TeamMail};
use crate::acting::Place;
use crate::check::Duties;
use crate::session::{Ask, Member};

#[cfg(test)]
mod tests;

pub(crate) struct TeamDuties(pub Arc<TeamChanges>);

impl Duties for TeamDuties {
    fn result_unread(&self, _lead: &Place, _worker: &Place) {}

    fn asks_the_lead(&self, _lead: &Place, _worker: &Place, _asks: &[Ask]) {}

    fn worker_gone(&self, lead: &Place, worker: &Member) {
        let (changes, lead, worker) = (self.0.clone(), lead.clone(), worker.clone());
        tokio::spawn(async move { changes.let_go_of(&lead, &worker).await });
    }
}

impl TeamChanges {
    async fn let_go_of(&self, lead: &Place, worker: &Member) {
        let _turn = self.turns.turn(&lead.session).await;
        if !self.is_named_and_gone(lead, worker) {
            return;
        }
        let told = self.tell(lead, &self.of_the_removal(worker)).await;
        let done = match told {
            Err(e) if !is_gone(&e) => Err(e),
            _ => self.take_out(lead, worker).await,
        };
        if let Err(ActError::Refused { code, message }) = done {
            self.log.error(&format!(
                "Couldn't tell session {} that worker {} was removed: {code}: {message}",
                lead.session, worker.session
            ));
        }
    }

    fn is_named_and_gone(&self, lead: &Place, worker: &Member) -> bool {
        let team = self.live.get(lead).and_then(|seen| seen.session.team);
        let is_named = team.is_some_and(|team| {
            let mut named = team.elsewhere.iter();
            team.hub == self.own.id && named.any(|named| named.session == worker.session)
        });
        let mut seen = self.live.all().into_iter();
        is_named && !seen.any(|seen| seen.session.id == worker.session)
    }

    fn of_the_removal(&self, worker: &Member) -> TeamMail {
        let last = self.live.last_seen(&worker.session);
        let (title, agent) = match last {
            Some(last) => (last.title, last.agent_name),
            None => (worker.title.clone(), String::new()),
        };
        let from = MailFrom {
            session: worker.session.clone(),
            title,
            agent,
            machine: worker.machine.clone(),
        };
        let how = LeftHow::Removed;
        TeamMail {
            id: format!("{}:removed", worker.session),
            mail: report_mail(ReportState::Left { how }, from, None),
            wake: true,
            start: false,
        }
    }

    async fn take_out(&self, lead: &Place, worker: &Member) -> Result<(), ActError> {
        let Some(mut seen) = self.live.get(lead) else {
            return Ok(());
        };
        if let Some(team) = &mut seen.session.team {
            let named = &mut team.elsewhere;
            named.retain(|named| named.session != worker.session);
        }
        let team = self.team_of(&seen);
        self.write_team(&seen, team).await
    }
}
