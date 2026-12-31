use std::collections::HashSet;
use std::sync::{MutexGuard, PoisonError};

use super::{TeamChanges, again_if_lost, is_gone};
use crate::act::ActError;
use crate::acting::Place;
use crate::live::{LiveSessions, Opening, Seen};
use crate::open::{LEAD_NOT_KNOWN, RESEND_AFTER, TAKEN};

const NOW_LED: &str = "This session is a worker of another one now.";
const REMOVED: &str = "The worker was removed while it was starting.";

impl TeamChanges {
    pub(crate) async fn take_in(&self, lead: &Place, worker: &Place) -> Result<(), String> {
        let _turn = self.turns.turn(&lead.session).await;
        let everyone = self.everyone();
        let find = |place: &Place| everyone.seen.iter().find(|seen| seen.place == *place);
        let its_lead: &Seen = find(lead).ok_or(LEAD_NOT_KNOWN)?;
        let opened = find(worker).ok_or(REMOVED)?;
        if opened.session.led_by() != Some(&lead.session) {
            return Ok(());
        }
        if its_lead.session.lead.is_some() {
            return Err(NOW_LED.to_string());
        }
        if self.why_not_its_team(its_lead).is_some() {
            return Err(TAKEN.to_string());
        }
        let mut wanted = its_lead.clone();
        let team = wanted.session.team.get_or_insert_with(|| self.new_team());
        let is_named = team.elsewhere.iter().any(|m| m.session == worker.session);
        if worker.machine != lead.machine && !is_named {
            team.elsewhere.extend(everyone.as_member(opened));
        }
        let team = self.team_of(&wanted);
        if team == its_lead.session.team {
            return Ok(());
        }
        let written = self.write_team(its_lead, team).await;
        written.map_err(|e| e.to_string())
    }

    pub(crate) async fn settle_after_failure(&self, lead: &Place, opening: Opening) {
        let failed_at = self.live.now();
        let machine = opening.machine.clone();
        self.follower.read_again(&machine);
        let is_read = |live: &LiveSessions| live.was_read_after(&machine, failed_at);
        self.live.wait_until(is_read).await;
        drop(opening);
        loop {
            let is_known =
                |live: &LiveSessions| live.is_whole(&lead.machine) || live.get(lead).is_none();
            self.live.wait_until(is_known).await;
            let settled = self.settle_first_team(lead).await;
            match settled {
                Err(ActError::Unknown | ActError::Offline { .. }) => {
                    tokio::time::sleep(RESEND_AFTER).await;
                }
                Err(e) => {
                    let id = &lead.session;
                    let what = format!("Couldn't settle the team of session {id}: {e}");
                    self.log.error(&what);
                    return;
                }
                Ok(()) => return,
            }
        }
    }

    async fn settle_first_team(&self, lead: &Place) -> Result<(), ActError> {
        let _turn = self.turns.turn(&lead.session).await;
        let is_alone = |seen: Seen| seen.session.team.is_none() && seen.session.lead.is_none();
        if self.live.get(lead).is_some_and(is_alone) {
            self.settle(lead).await?;
        }
        Ok(())
    }

    pub(crate) async fn undo(&self, worker: &Place) {
        self.undone().insert(worker.session.clone());
        let freed = again_if_lost(|| self.acting.set_lead(worker, None)).await;
        if let Err(e) = freed {
            self.log.error(&format!(
                "Couldn't free worker {} before it is removed: {e}",
                worker.session
            ));
        }
        let removed = again_if_lost(|| self.acting.remove(worker)).await;
        match removed {
            Ok(()) => {}
            Err(e) if is_gone(&e) => {}
            Err(e) => {
                if e != ActError::Unknown {
                    self.undone().remove(&worker.session);
                }
                self.log.error(&format!(
                    "Couldn't remove worker {}, which could not be added to its team: {e}",
                    worker.session
                ));
            }
        }
    }

    pub(super) fn was_undone(&self, worker: &str) -> bool {
        self.undone().contains(worker)
    }

    fn undone(&self) -> MutexGuard<'_, HashSet<String>> {
        self.undone.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
